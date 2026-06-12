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
    autonomy::service::AutonomyAppService, channel::service::ChannelAppService,
    extensions::service::ExtensionsAppService, learning::service::LearningAppService,
    memory::service::MemoryAppService, session::service::SessionAppService,
    session_runtime::SessionRuntimeAppService, stewardship::service::StewardshipAppService,
    task::service::TaskAppService,
};

pub struct ZenAgentApp<Runtime> {
    runtime: Runtime,
}

impl<Runtime> ZenAgentApp<Runtime> {
    pub fn new(runtime: Runtime) -> Self {
        Self { runtime }
    }

    pub fn runtime(&self) -> &Runtime {
        &self.runtime
    }

    pub fn into_runtime(self) -> Runtime {
        self.runtime
    }
}

impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    ZenAgentApp<
        SessionRuntimeAppService<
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
    >
where
    S: SessionStorePort,
    E: RuntimeEventStorePort,
    T: TaskStorePort
        + zen_agent_ports::TaskGraphStorePort
        + zen_agent_ports::TaskDelegationPlanStorePort,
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
    pub fn session(
        &self,
    ) -> SessionAppService<
        '_,
        SessionRuntimeAppService<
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
    > {
        self.runtime.session()
    }

    pub fn task(
        &self,
    ) -> TaskAppService<'_, S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    {
        self.runtime.task()
    }

    pub fn memory(
        &self,
    ) -> MemoryAppService<'_, S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    {
        self.runtime.memory()
    }

    pub fn learning(
        &self,
    ) -> LearningAppService<'_, S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    {
        self.runtime.learning()
    }

    pub fn channel(
        &self,
    ) -> ChannelAppService<'_, S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    {
        self.runtime.channel()
    }

    pub fn stewardship(
        &self,
    ) -> StewardshipAppService<
        '_,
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
        self.runtime.stewardship()
    }

    pub fn autonomy(
        &self,
    ) -> AutonomyAppService<'_, S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    {
        self.runtime.autonomy()
    }

    pub fn extensions(
        &self,
    ) -> ExtensionsAppService<
        '_,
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
        self.runtime.extensions()
    }

    pub async fn get_readiness(
        &self,
        request: crate::ReadinessRequest,
    ) -> anyhow::Result<crate::ReadinessSnapshot> {
        self.runtime.get_readiness(request).await
    }
}
