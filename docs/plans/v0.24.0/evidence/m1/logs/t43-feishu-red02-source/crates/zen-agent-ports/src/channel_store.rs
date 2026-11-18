use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use zen_agent_domain::{
    Channel, ChannelBindingDecision, ChannelBindingDecisionId, ChannelDeliveryPurpose, ChannelId,
    ChannelIdentityBinding, ChannelIdentityBindingId, ChannelIdentityBindingState,
    ChannelIngressDiagnostic, ChannelPairingPolicy, ChannelTaskDeliveryLink, ChannelThreadBinding,
    ChannelThreadBindingId, ChannelThreadBindingState, DeliveryAttempt, DeliveryAttemptId,
    EgressEvent, EgressEventId, FeishuCallbackEvidence, FeishuCallbackReceipt,
    FeishuChannelCheckEvidence, FeishuChannelConfig, IngressEvent, IngressEventId, SessionId, TaskId,
};

use crate::ChannelWorkerLeasePort;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LatestChannelDeliveryRecord {
    pub delivery_attempt: DeliveryAttempt,
    pub delivery_purpose: ChannelDeliveryPurpose,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelControlDeliveryEnqueueRequest {
    pub channel_trace_id: zen_agent_domain::ChannelTraceId,
    pub channel_id: ChannelId,
    pub thread_binding_id: ChannelThreadBindingId,
    pub body_text: String,
    pub now: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelControlDeliveryEnqueueOutcome {
    pub egress_event: EgressEvent,
    pub delivery_attempt: DeliveryAttempt,
}

#[async_trait]
pub trait ChannelStorePort: ChannelWorkerLeasePort + Send + Sync {
    async fn upsert_channel(&self, channel: Channel) -> Result<Channel>;
    async fn get_channel(&self, channel_id: &ChannelId) -> Result<Option<Channel>>;
    async fn update_channel_pairing_policy(
        &self,
        channel_id: &ChannelId,
        policy: ChannelPairingPolicy,
    ) -> Result<Option<Channel>>;
    async fn update_channel_im_controls_enabled(
        &self,
        channel_id: &ChannelId,
        enabled: bool,
    ) -> Result<Option<Channel>>;
    async fn get_channel_by_adapter_id(&self, adapter_id: &str) -> Result<Option<Channel>>;
    async fn list_channels(&self) -> Result<Vec<Channel>>;
    async fn set_channel_enabled(
        &self,
        channel_id: &ChannelId,
        enabled: bool,
    ) -> Result<Option<Channel>>;
    async fn upsert_identity_binding(
        &self,
        binding: ChannelIdentityBinding,
    ) -> Result<ChannelIdentityBinding>;
    async fn reset_identity_binding(
        &self,
        binding_id: &ChannelIdentityBindingId,
    ) -> Result<Option<ChannelIdentityBinding>>;
    async fn get_identity_binding(
        &self,
        channel_id: &ChannelId,
        external_user_id: &str,
    ) -> Result<Option<ChannelIdentityBinding>>;
    async fn update_identity_binding_state(
        &self,
        binding_id: &ChannelIdentityBindingId,
        state: ChannelIdentityBindingState,
    ) -> Result<Option<ChannelIdentityBinding>>;
    async fn upsert_thread_binding(
        &self,
        binding: ChannelThreadBinding,
    ) -> Result<ChannelThreadBinding>;
    async fn get_thread_binding(
        &self,
        channel_id: &ChannelId,
        external_thread_id: &str,
    ) -> Result<Option<ChannelThreadBinding>>;
    async fn list_thread_bindings(
        &self,
        channel_id: Option<&ChannelId>,
    ) -> Result<Vec<ChannelThreadBinding>>;
    async fn update_thread_binding_state(
        &self,
        binding_id: &ChannelThreadBindingId,
        state: ChannelThreadBindingState,
    ) -> Result<Option<ChannelThreadBinding>>;
    async fn rebind_thread(
        &self,
        binding_id: &ChannelThreadBindingId,
        session_id: SessionId,
        workspace_id: String,
    ) -> Result<Option<ChannelThreadBinding>>;
    async fn record_ingress_event(&self, event: IngressEvent) -> Result<IngressEvent>;
    /// Resolve a durable ingress receipt within an already authorized session.
    /// Implementations must fail closed if exact receipt lookup is unavailable.
    async fn channel_task_id_for_ingress(
        &self,
        _ingress_id: &IngressEventId,
        _session_id: &SessionId,
    ) -> Result<Option<TaskId>> {
        anyhow::bail!("channel.ingress.receipt_lookup_unavailable")
    }
    async fn get_ingress_event_by_external_message_id(
        &self,
        channel_id: &ChannelId,
        external_message_id: &str,
    ) -> Result<Option<IngressEvent>>;
    async fn record_ingress_diagnostic(
        &self,
        diagnostic: ChannelIngressDiagnostic,
    ) -> Result<ChannelIngressDiagnostic>;
    async fn get_latest_ingress_diagnostic(
        &self,
        channel_id: &ChannelId,
        external_message_id: &str,
    ) -> Result<Option<ChannelIngressDiagnostic>>;
    async fn list_ingress_diagnostics(
        &self,
        channel_id: Option<&ChannelId>,
        limit: usize,
    ) -> Result<Vec<ChannelIngressDiagnostic>>;
    async fn record_egress_event(&self, event: EgressEvent) -> Result<EgressEvent>;
    async fn get_egress_event(
        &self,
        egress_event_id: &EgressEventId,
    ) -> Result<Option<EgressEvent>>;
    async fn enqueue_delivery_attempt(&self, attempt: DeliveryAttempt) -> Result<DeliveryAttempt>;
    async fn get_delivery_attempt(
        &self,
        attempt_id: &DeliveryAttemptId,
    ) -> Result<Option<DeliveryAttempt>>;
    async fn get_latest_delivery_for_thread(
        &self,
        thread_binding_id: &ChannelThreadBindingId,
    ) -> Result<Option<LatestChannelDeliveryRecord>>;
    async fn enqueue_control_delivery(
        &self,
        request: ChannelControlDeliveryEnqueueRequest,
    ) -> Result<ChannelControlDeliveryEnqueueOutcome>;
    async fn record_task_delivery_link(
        &self,
        link: ChannelTaskDeliveryLink,
    ) -> Result<ChannelTaskDeliveryLink>;
    async fn get_task_delivery_link(
        &self,
        task_id: &TaskId,
        delivery_purpose: &str,
    ) -> Result<Option<ChannelTaskDeliveryLink>>;
    async fn update_delivery_attempt(&self, attempt: DeliveryAttempt) -> Result<DeliveryAttempt>;
    async fn list_delivery_attempts(&self, limit: usize) -> Result<Vec<DeliveryAttempt>>;
    async fn list_due_delivery_attempts(
        &self,
        now: OffsetDateTime,
        limit: usize,
    ) -> Result<Vec<DeliveryAttempt>>;
    async fn record_binding_decision(
        &self,
        decision: ChannelBindingDecision,
    ) -> Result<ChannelBindingDecision>;
    async fn get_binding_decision(
        &self,
        decision_id: &ChannelBindingDecisionId,
    ) -> Result<Option<ChannelBindingDecision>>;
    async fn list_binding_decisions(
        &self,
        channel_id: Option<&ChannelId>,
        limit: usize,
    ) -> Result<Vec<ChannelBindingDecision>>;
    async fn upsert_feishu_channel_config(
        &self,
        config: FeishuChannelConfig,
    ) -> Result<FeishuChannelConfig>;
    async fn get_feishu_channel_config_by_adapter_id(
        &self,
        adapter_id: &str,
    ) -> Result<Option<FeishuChannelConfig>>;
    async fn record_feishu_channel_check_evidence(
        &self,
        evidence: FeishuChannelCheckEvidence,
    ) -> Result<FeishuChannelCheckEvidence>;
    async fn get_latest_feishu_channel_check_evidence(
        &self,
        adapter_id: &str,
    ) -> Result<Option<FeishuChannelCheckEvidence>>;
    async fn record_feishu_callback_evidence(
        &self,
        evidence: FeishuCallbackEvidence,
    ) -> Result<FeishuCallbackEvidence>;
    async fn get_latest_feishu_callback_evidence(
        &self,
        adapter_id: &str,
    ) -> Result<Option<FeishuCallbackEvidence>>;
    async fn record_feishu_callback_receipt(
        &self,
        receipt: FeishuCallbackReceipt,
    ) -> Result<FeishuCallbackReceipt>;
    async fn get_feishu_callback_receipt_by_event_dedupe_key(
        &self,
        adapter_id: &str,
        event_id_dedupe_key: &str,
    ) -> Result<Option<FeishuCallbackReceipt>>;
    async fn get_feishu_callback_receipt_by_message_dedupe_key(
        &self,
        adapter_id: &str,
        message_id_dedupe_key: &str,
    ) -> Result<Option<FeishuCallbackReceipt>>;
}
