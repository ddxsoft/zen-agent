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
    autonomy::api::{AutonomyDecisionRequest, GrantDelegationScopeRequest},
    autonomy::snapshot::{
        AutonomyAuditEventSnapshot, AutonomyDecisionSnapshot, AutonomyLevelSnapshot,
        DelegationScopeSnapshot,
    },
    session_runtime::SessionRuntimeAppService,
};

#[derive(Clone, Copy)]
pub struct AutonomyAppService<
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
    AutonomyAppService<'a, S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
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

    pub async fn set_workspace_autonomy_level(
        &self,
        workspace_id: &str,
        level: &str,
    ) -> Result<AutonomyLevelSnapshot> {
        self.runtime
            .set_workspace_autonomy_level(workspace_id, level)
            .await
    }

    pub async fn get_workspace_autonomy_level(
        &self,
        workspace_id: &str,
    ) -> Result<AutonomyLevelSnapshot> {
        self.runtime
            .get_workspace_autonomy_level(workspace_id)
            .await
    }

    pub async fn grant_delegation_scope(
        &self,
        request: GrantDelegationScopeRequest,
    ) -> Result<DelegationScopeSnapshot> {
        self.runtime.grant_delegation_scope(request).await
    }

    pub async fn revoke_delegation_scope(
        &self,
        delegation_scope_id: &str,
        revoke_reason: String,
    ) -> Result<Option<DelegationScopeSnapshot>> {
        self.runtime
            .revoke_delegation_scope(delegation_scope_id, revoke_reason)
            .await
    }

    pub async fn list_delegation_scopes(
        &self,
        workspace_id: &str,
        state: Option<String>,
        limit: usize,
    ) -> Result<Vec<DelegationScopeSnapshot>> {
        self.runtime
            .list_delegation_scopes(workspace_id, state, limit)
            .await
    }

    pub async fn decide_autonomy(
        &self,
        request: AutonomyDecisionRequest,
    ) -> Result<AutonomyDecisionSnapshot> {
        self.runtime.decide_autonomy(request).await
    }

    pub async fn list_autonomy_audit_events(
        &self,
        workspace_id: &str,
        limit: usize,
    ) -> Result<Vec<AutonomyAuditEventSnapshot>> {
        self.runtime
            .list_autonomy_audit_events(workspace_id, limit)
            .await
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
    pub fn autonomy(
        &self,
    ) -> AutonomyAppService<'_, S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    {
        AutonomyAppService::new(self)
    }
}
