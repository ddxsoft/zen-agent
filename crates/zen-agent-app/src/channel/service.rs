use std::marker::PhantomData;

use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::FeishuChannelConfig;
use zen_agent_ports::{FeishuCallbackVerifierPort, FeishuOutboundTransportPort};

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
};

#[async_trait]
pub(crate) trait ChannelRuntimeFacade: Send + Sync {
    async fn ensure_builtin_channel_seeds(&self) -> Result<Vec<ChannelSnapshot>>;
    async fn list_channels(&self) -> Result<Vec<ChannelSnapshot>>;
    async fn enable_channel_by_adapter_id(&self, adapter_id: &str) -> Result<ChannelSnapshot>;
    async fn disable_channel_by_adapter_id(&self, adapter_id: &str) -> Result<ChannelSnapshot>;
    async fn test_channel_transport(
        &self,
        adapter_id: &str,
    ) -> Result<ChannelTransportTestSnapshot>;
    async fn poll_channel_transport(
        &self,
        adapter_id: &str,
        cursor: Option<String>,
        limit: usize,
    ) -> Result<ChannelTransportPollSnapshot>;
    async fn submit_channel_ingress(
        &self,
        request: ChannelIngressRequest,
    ) -> Result<ChannelIngressResult>;
    async fn upsert_feishu_channel_config(
        &self,
        config: FeishuChannelConfig,
    ) -> Result<FeishuChannelConfig>;
    async fn submit_feishu_callback_ingress(
        &self,
        request: FeishuCallbackIngressRequest,
        verifier: &(dyn FeishuCallbackVerifierPort + Send + Sync),
    ) -> Result<FeishuCallbackIngressResult>;
    async fn run_feishu_transport_check(
        &self,
        request: FeishuTransportCheckRequest,
        transport: &(dyn FeishuOutboundTransportPort + Send + Sync),
    ) -> Result<FeishuTransportCheckSnapshot>;
    async fn list_channel_identity_bindings(
        &self,
        adapter_id: Option<&str>,
    ) -> Result<Vec<ChannelIdentityBindingSnapshot>>;
    async fn approve_channel_binding(
        &self,
        request: ChannelBindingReviewRequest,
    ) -> Result<ChannelBindingDecisionSnapshot>;
    async fn reject_channel_binding(
        &self,
        request: ChannelBindingReviewRequest,
    ) -> Result<ChannelBindingDecisionSnapshot>;
    async fn reset_channel_identity_binding(
        &self,
        binding_id: &str,
        reason: String,
        operator_id: String,
    ) -> Result<Option<ChannelIdentityBindingSnapshot>>;
    async fn reset_channel_thread_binding(
        &self,
        binding_id: &str,
        reason: String,
        operator_id: String,
    ) -> Result<Option<ChannelThreadBindingSnapshot>>;
    async fn rebind_channel_thread(
        &self,
        binding_id: &str,
        session_id: &str,
        workspace_id: String,
        reason: String,
        operator_id: String,
    ) -> Result<Option<ChannelThreadBindingSnapshot>>;
    async fn list_channel_thread_bindings(
        &self,
        adapter_id: Option<&str>,
    ) -> Result<Vec<ChannelThreadBindingSnapshot>>;
    async fn list_channel_binding_decisions(
        &self,
        adapter_id: &str,
        limit: usize,
    ) -> Result<Vec<ChannelBindingDecisionSnapshot>>;
    async fn list_channel_ingress_diagnostics(
        &self,
        adapter_id: &str,
        limit: usize,
    ) -> Result<Vec<ChannelIngressDiagnosticSnapshot>>;
    async fn queue_channel_assistant_response(
        &self,
        task_id: &str,
        payload_json: String,
    ) -> Result<QueuedChannelDeliverySnapshot>;
    async fn list_channel_delivery_attempts(
        &self,
        limit: usize,
    ) -> Result<Vec<ChannelDeliveryAttemptSnapshot>>;
    async fn tick_channel_delivery(&self, limit: usize) -> Result<ChannelDeliveryTickResult>;
    async fn tick_channel_transport_delivery(
        &self,
        adapter_id: &str,
        limit: usize,
    ) -> Result<ChannelDeliveryTickResult>;
    async fn tick_feishu_delivery(
        &self,
        adapter_id: &str,
        limit: usize,
        transport: &(dyn FeishuOutboundTransportPort + Send + Sync),
    ) -> Result<ChannelDeliveryTickResult>;
}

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
    facade: &'a dyn ChannelRuntimeFacade,
    _marker: PhantomData<(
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
    )>,
}

impl<'a, S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    ChannelAppService<'a, S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
{
    pub(crate) fn new(facade: &'a dyn ChannelRuntimeFacade) -> Self {
        Self {
            facade,
            _marker: PhantomData,
        }
    }

    pub async fn ensure_builtin_channel_seeds(&self) -> Result<Vec<ChannelSnapshot>> {
        self.facade.ensure_builtin_channel_seeds().await
    }

    pub async fn list_channels(&self) -> Result<Vec<ChannelSnapshot>> {
        self.facade.list_channels().await
    }

    pub async fn enable_channel_by_adapter_id(&self, adapter_id: &str) -> Result<ChannelSnapshot> {
        self.facade.enable_channel_by_adapter_id(adapter_id).await
    }

    pub async fn disable_channel_by_adapter_id(&self, adapter_id: &str) -> Result<ChannelSnapshot> {
        self.facade.disable_channel_by_adapter_id(adapter_id).await
    }

    pub async fn test_channel_transport(
        &self,
        adapter_id: &str,
    ) -> Result<ChannelTransportTestSnapshot> {
        self.facade.test_channel_transport(adapter_id).await
    }

    pub async fn poll_channel_transport(
        &self,
        adapter_id: &str,
        cursor: Option<String>,
        limit: usize,
    ) -> Result<ChannelTransportPollSnapshot> {
        self.facade
            .poll_channel_transport(adapter_id, cursor, limit)
            .await
    }

    pub async fn submit_channel_ingress(
        &self,
        request: ChannelIngressRequest,
    ) -> Result<ChannelIngressResult> {
        self.facade.submit_channel_ingress(request).await
    }

    pub async fn upsert_feishu_channel_config(
        &self,
        config: FeishuChannelConfig,
    ) -> Result<FeishuChannelConfig> {
        self.facade.upsert_feishu_channel_config(config).await
    }

    pub async fn submit_feishu_callback_ingress<V>(
        &self,
        request: FeishuCallbackIngressRequest,
        verifier: &V,
    ) -> Result<FeishuCallbackIngressResult>
    where
        V: FeishuCallbackVerifierPort,
    {
        self.facade
            .submit_feishu_callback_ingress(request, verifier)
            .await
    }

    pub async fn run_feishu_transport_check<F>(
        &self,
        request: FeishuTransportCheckRequest,
        transport: &F,
    ) -> Result<FeishuTransportCheckSnapshot>
    where
        F: FeishuOutboundTransportPort,
    {
        self.facade
            .run_feishu_transport_check(request, transport)
            .await
    }

    pub async fn list_channel_identity_bindings(
        &self,
        adapter_id: Option<&str>,
    ) -> Result<Vec<ChannelIdentityBindingSnapshot>> {
        self.facade.list_channel_identity_bindings(adapter_id).await
    }

    pub async fn approve_channel_binding(
        &self,
        request: ChannelBindingReviewRequest,
    ) -> Result<ChannelBindingDecisionSnapshot> {
        self.facade.approve_channel_binding(request).await
    }

    pub async fn reject_channel_binding(
        &self,
        request: ChannelBindingReviewRequest,
    ) -> Result<ChannelBindingDecisionSnapshot> {
        self.facade.reject_channel_binding(request).await
    }

    pub async fn reset_channel_identity_binding(
        &self,
        binding_id: &str,
        reason: String,
        operator_id: String,
    ) -> Result<Option<ChannelIdentityBindingSnapshot>> {
        self.facade
            .reset_channel_identity_binding(binding_id, reason, operator_id)
            .await
    }

    pub async fn reset_channel_thread_binding(
        &self,
        binding_id: &str,
        reason: String,
        operator_id: String,
    ) -> Result<Option<ChannelThreadBindingSnapshot>> {
        self.facade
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
        self.facade
            .rebind_channel_thread(binding_id, session_id, workspace_id, reason, operator_id)
            .await
    }

    pub async fn list_channel_thread_bindings(
        &self,
        adapter_id: Option<&str>,
    ) -> Result<Vec<ChannelThreadBindingSnapshot>> {
        self.facade.list_channel_thread_bindings(adapter_id).await
    }

    pub async fn list_channel_binding_decisions(
        &self,
        adapter_id: &str,
        limit: usize,
    ) -> Result<Vec<ChannelBindingDecisionSnapshot>> {
        self.facade
            .list_channel_binding_decisions(adapter_id, limit)
            .await
    }

    pub async fn list_channel_ingress_diagnostics(
        &self,
        adapter_id: &str,
        limit: usize,
    ) -> Result<Vec<ChannelIngressDiagnosticSnapshot>> {
        self.facade
            .list_channel_ingress_diagnostics(adapter_id, limit)
            .await
    }

    pub async fn queue_channel_assistant_response(
        &self,
        task_id: &str,
        payload_json: String,
    ) -> Result<QueuedChannelDeliverySnapshot> {
        self.facade
            .queue_channel_assistant_response(task_id, payload_json)
            .await
    }

    pub async fn list_channel_delivery_attempts(
        &self,
        limit: usize,
    ) -> Result<Vec<ChannelDeliveryAttemptSnapshot>> {
        self.facade.list_channel_delivery_attempts(limit).await
    }

    pub async fn tick_channel_delivery(&self, limit: usize) -> Result<ChannelDeliveryTickResult> {
        self.facade.tick_channel_delivery(limit).await
    }

    pub async fn tick_channel_transport_delivery(
        &self,
        adapter_id: &str,
        limit: usize,
    ) -> Result<ChannelDeliveryTickResult> {
        self.facade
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
        F: FeishuOutboundTransportPort,
    {
        self.facade
            .tick_feishu_delivery(adapter_id, limit, transport)
            .await
    }
}
