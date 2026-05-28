use anyhow::Result;
use zen_agent_domain::FeishuChannelConfig;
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
    channel::api::{
        ChannelBindingReviewRequest, ChannelIngressRequest, ChannelIngressResult,
        FeishuCallbackIngressRequest, FeishuCallbackIngressResult, FeishuTransportCheckRequest,
    },
    channel::snapshot::{
        ChannelBindingDecisionSnapshot, ChannelDeliveryAttemptSnapshot, ChannelDeliveryTickResult,
        ChannelIdentityBindingSnapshot, ChannelIngressDiagnosticSnapshot, ChannelSnapshot,
        ChannelThreadBindingSnapshot, ChannelTransportPollSnapshot, ChannelTransportTestSnapshot,
        FeishuTransportCheckSnapshot, QueuedChannelDeliverySnapshot,
    },
    session_runtime::SessionRuntimeAppService,
};

#[derive(Clone, Copy)]
pub struct ChannelAppService<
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
    ChannelAppService<'a, S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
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

    pub async fn ensure_builtin_channel_seeds(&self) -> Result<Vec<ChannelSnapshot>> {
        self.runtime.ensure_builtin_channel_seeds().await
    }

    pub async fn list_channels(&self) -> Result<Vec<ChannelSnapshot>> {
        self.runtime.list_channels().await
    }

    pub async fn enable_channel_by_adapter_id(&self, adapter_id: &str) -> Result<ChannelSnapshot> {
        self.runtime.enable_channel_by_adapter_id(adapter_id).await
    }

    pub async fn disable_channel_by_adapter_id(&self, adapter_id: &str) -> Result<ChannelSnapshot> {
        self.runtime.disable_channel_by_adapter_id(adapter_id).await
    }

    pub async fn test_channel_transport(
        &self,
        adapter_id: &str,
    ) -> Result<ChannelTransportTestSnapshot> {
        self.runtime.test_channel_transport(adapter_id).await
    }

    pub async fn poll_channel_transport(
        &self,
        adapter_id: &str,
        cursor: Option<String>,
        limit: usize,
    ) -> Result<ChannelTransportPollSnapshot> {
        self.runtime
            .poll_channel_transport(adapter_id, cursor, limit)
            .await
    }

    pub async fn submit_channel_ingress(
        &self,
        request: ChannelIngressRequest,
    ) -> Result<ChannelIngressResult> {
        self.runtime.submit_channel_ingress(request).await
    }

    pub async fn upsert_feishu_channel_config(
        &self,
        config: FeishuChannelConfig,
    ) -> Result<FeishuChannelConfig> {
        self.runtime.upsert_feishu_channel_config(config).await
    }

    pub async fn submit_feishu_callback_ingress<V>(
        &self,
        request: FeishuCallbackIngressRequest,
        verifier: &V,
    ) -> Result<FeishuCallbackIngressResult>
    where
        V: zen_agent_ports::FeishuCallbackVerifierPort,
    {
        self.runtime
            .submit_feishu_callback_ingress(request, verifier)
            .await
    }

    pub async fn run_feishu_transport_check<F>(
        &self,
        request: FeishuTransportCheckRequest,
        transport: &F,
    ) -> Result<FeishuTransportCheckSnapshot>
    where
        F: zen_agent_ports::FeishuOutboundTransportPort,
    {
        self.runtime
            .run_feishu_transport_check(request, transport)
            .await
    }

    pub async fn list_channel_identity_bindings(
        &self,
        adapter_id: Option<&str>,
    ) -> Result<Vec<ChannelIdentityBindingSnapshot>> {
        self.runtime
            .list_channel_identity_bindings(adapter_id)
            .await
    }

    pub async fn approve_channel_binding(
        &self,
        request: ChannelBindingReviewRequest,
    ) -> Result<ChannelBindingDecisionSnapshot> {
        self.runtime.approve_channel_binding(request).await
    }

    pub async fn reject_channel_binding(
        &self,
        request: ChannelBindingReviewRequest,
    ) -> Result<ChannelBindingDecisionSnapshot> {
        self.runtime.reject_channel_binding(request).await
    }

    pub async fn reset_channel_identity_binding(
        &self,
        binding_id: &str,
        reason: String,
        operator_id: String,
    ) -> Result<Option<ChannelIdentityBindingSnapshot>> {
        self.runtime
            .reset_channel_identity_binding(binding_id, reason, operator_id)
            .await
    }

    pub async fn reset_channel_thread_binding(
        &self,
        binding_id: &str,
        reason: String,
        operator_id: String,
    ) -> Result<Option<ChannelThreadBindingSnapshot>> {
        self.runtime
            .reset_channel_thread_binding(binding_id, reason, operator_id)
            .await
    }

    pub async fn rebind_channel_thread(
        &self,
        binding_id: &str,
        session_id: &str,
        workspace_id: String,
        reason: String,
        operator_id: String,
    ) -> Result<Option<ChannelThreadBindingSnapshot>> {
        self.runtime
            .rebind_channel_thread(binding_id, session_id, workspace_id, reason, operator_id)
            .await
    }

    pub async fn list_channel_thread_bindings(
        &self,
        adapter_id: Option<&str>,
    ) -> Result<Vec<ChannelThreadBindingSnapshot>> {
        self.runtime.list_channel_thread_bindings(adapter_id).await
    }

    pub async fn list_channel_binding_decisions(
        &self,
        adapter_id: &str,
        limit: usize,
    ) -> Result<Vec<ChannelBindingDecisionSnapshot>> {
        self.runtime
            .list_channel_binding_decisions(Some(adapter_id), limit)
            .await
    }

    pub async fn list_channel_ingress_diagnostics(
        &self,
        adapter_id: &str,
        limit: usize,
    ) -> Result<Vec<ChannelIngressDiagnosticSnapshot>> {
        self.runtime
            .list_channel_ingress_diagnostics(Some(adapter_id), limit)
            .await
    }

    pub async fn queue_channel_assistant_response(
        &self,
        task_id: &str,
        payload_json: String,
    ) -> Result<QueuedChannelDeliverySnapshot> {
        self.runtime
            .queue_channel_assistant_response(task_id, payload_json)
            .await
    }

    pub async fn list_channel_delivery_attempts(
        &self,
        limit: usize,
    ) -> Result<Vec<ChannelDeliveryAttemptSnapshot>> {
        self.runtime.list_channel_delivery_attempts(limit).await
    }

    pub async fn tick_channel_delivery(&self, limit: usize) -> Result<ChannelDeliveryTickResult> {
        self.runtime.tick_channel_delivery(limit).await
    }

    pub async fn tick_channel_transport_delivery(
        &self,
        adapter_id: &str,
        limit: usize,
    ) -> Result<ChannelDeliveryTickResult> {
        self.runtime
            .tick_channel_transport_delivery(adapter_id, limit)
            .await
    }

    pub async fn tick_feishu_delivery<F>(
        &self,
        adapter_id: &str,
        limit: usize,
        transport: &F,
    ) -> Result<ChannelDeliveryTickResult>
    where
        F: zen_agent_ports::FeishuOutboundTransportPort,
    {
        self.runtime
            .tick_feishu_delivery(adapter_id, limit, transport)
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
    pub fn channel(
        &self,
    ) -> ChannelAppService<'_, S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    {
        ChannelAppService::new(self)
    }
}
