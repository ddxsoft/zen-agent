// M4 compatibility facade: bounded app service accessors for SessionRuntimeAppService.
use super::*;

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
    pub fn session(&self) -> SessionAppService<'_, M>
    where
        H: Sync,
    {
        SessionAppService::new(
            self.runtime_architecture_ref(),
            self.runtime_architecture_ref(),
            &self.skill_attachment_policy_source,
            &self.chat_model,
        )
    }

    pub fn task(&self) -> TaskAppService<'_, T>
    where
        T: TaskGraphStorePort + TaskDelegationPlanStorePort,
    {
        TaskAppService::new(
            self.runtime_architecture_ref(),
            self.task_store_ref(),
            self.runtime_architecture_ref(),
            self.runtime_architecture_ref(),
        )
    }

    pub fn memory(&self) -> MemoryAppService<'_> {
        MemoryAppService::new(self.runtime_architecture.memory_service())
    }

    pub fn learning(&self) -> LearningAppService<'_> {
        LearningAppService::new(self.runtime_architecture.learning_service())
    }

    pub fn channel(&self) -> ChannelAppService<'_> {
        ChannelAppService::new(
            self.runtime_architecture_ref(),
            self.runtime_architecture_ref(),
        )
    }

    pub fn stewardship(&self) -> StewardshipAppService<'_> {
        StewardshipAppService::new(
            self.runtime_architecture_ref(),
            self.runtime_architecture_ref(),
            self.runtime_architecture_ref(),
        )
    }

    pub fn extensions(&self) -> ExtensionsAppService<'_> {
        ExtensionsAppService::new(self.runtime_architecture_ref())
    }

    pub fn autonomy(&self) -> AutonomyAppService<'_> {
        AutonomyAppService::new(self.runtime_architecture.autonomy_service())
    }
}
