use async_trait::async_trait;
use time::Duration;
use zen_agent_domain::{ChannelDeliveryGovernancePolicy, FeishuChannelConfig};
use zen_agent_ports::FeishuCallbackVerifierPort;

use crate::{
    app::{
        core_types::PreparedSubmitForSessionInput,
        services::channel::{
            ChannelIngressPromptSubmit, ChannelIngressPromptSubmitExecutionPort,
            ChannelIngressWorkflowStep, ChannelTransportPollWorkflow,
            FeishuCallbackIngressWorkflowStep, GatewayPromptSubmitExecutionPort,
        },
    },
    channel::{
        api::{ChannelIngressResult, ConfigureChannelDeliveryGovernanceRequest},
        service::{ChannelIngressPromptSubmitRunner, ChannelRuntimeBoundary},
        snapshot::{
            ChannelBindingDecisionSnapshot, ChannelDeliveryAttemptSnapshot,
            ChannelDeliveryTickResult, ChannelDeliveryWorkerStatusSnapshot,
            ChannelIdentityBindingSnapshot, ChannelIngressDiagnosticSnapshot, ChannelSnapshot,
            ChannelThreadBindingSnapshot, ChannelTraceListItemSnapshot, ChannelTraceSnapshot,
            ChannelTransportTestSnapshot, FeishuTransportCheckSnapshot,
            QueuedChannelDeliverySnapshot,
        },
        workflow::stream::{ChannelStreamSupervisorInput, ChannelStreamSupervisorOutcome},
    },
    session::{api::SubmitPromptResult, workflow::skill_attachment::SkillAttachmentResolution},
};

use super::RuntimeArchitecture;

#[async_trait]
impl ChannelRuntimeBoundary for RuntimeArchitecture {
    async fn submit_gateway_prompt(
        &self,
        gateway_name: String,
        external_thread_id: String,
        prompt_text: String,
        skill_names: Vec<String>,
    ) -> anyhow::Result<crate::channel::api::GatewaySubmitPromptResult> {
        RuntimeArchitecture::submit_gateway_prompt(
            self,
            gateway_name,
            external_thread_id,
            prompt_text,
            skill_names,
        )
        .await
    }

    async fn ensure_builtin_channel_seeds(&self) -> anyhow::Result<Vec<ChannelSnapshot>> {
        RuntimeArchitecture::ensure_builtin_channel_seeds(self).await
    }

    async fn list_channels(&self) -> anyhow::Result<Vec<ChannelSnapshot>> {
        RuntimeArchitecture::list_channels(self).await
    }

    async fn inspect_channel_trace(
        &self,
        channel_trace_id: &str,
    ) -> anyhow::Result<ChannelTraceSnapshot> {
        RuntimeArchitecture::inspect_channel_trace(self, channel_trace_id).await
    }

    async fn list_channel_traces(
        &self,
        adapter_id: Option<&str>,
        limit: usize,
    ) -> anyhow::Result<Vec<ChannelTraceListItemSnapshot>> {
        RuntimeArchitecture::list_channel_traces(self, adapter_id, limit).await
    }

    async fn set_channel_enabled_for_actor(
        &self,
        actor: &zen_agent_domain::ActorContext,
        adapter_id: &str,
        enabled: bool,
    ) -> anyhow::Result<ChannelSnapshot> {
        RuntimeArchitecture::set_channel_enabled_for_actor(self, actor, adapter_id, enabled).await
    }

    async fn enable_channel_by_adapter_id(
        &self,
        adapter_id: &str,
    ) -> anyhow::Result<ChannelSnapshot> {
        RuntimeArchitecture::enable_channel_by_adapter_id(self, adapter_id).await
    }

    async fn disable_channel_by_adapter_id(
        &self,
        adapter_id: &str,
    ) -> anyhow::Result<ChannelSnapshot> {
        RuntimeArchitecture::disable_channel_by_adapter_id(self, adapter_id).await
    }

    async fn test_channel_transport(
        &self,
        adapter_id: &str,
    ) -> anyhow::Result<ChannelTransportTestSnapshot> {
        RuntimeArchitecture::test_channel_transport(self, adapter_id).await
    }

    async fn poll_channel_transport(
        &self,
        adapter_id: &str,
        cursor: Option<String>,
        limit: usize,
    ) -> anyhow::Result<ChannelTransportPollWorkflow> {
        RuntimeArchitecture::poll_channel_transport(self, adapter_id, cursor, limit).await
    }

    async fn configure_channel_delivery_governance(
        &self,
        request: ConfigureChannelDeliveryGovernanceRequest,
    ) -> anyhow::Result<ChannelDeliveryGovernancePolicy> {
        RuntimeArchitecture::configure_channel_delivery_governance(self, request).await
    }

    async fn configure_channel_im_controls(
        &self,
        request: crate::channel::api::ConfigureChannelImControlsRequest,
    ) -> anyhow::Result<crate::channel::snapshot::ChannelSnapshot> {
        RuntimeArchitecture::configure_channel_im_controls(self, request).await
    }

    async fn configure_channel_pairing(
        &self,
        request: crate::channel::api::ConfigureChannelPairingRequest,
    ) -> anyhow::Result<crate::channel::snapshot::ChannelSnapshot> {
        RuntimeArchitecture::configure_channel_pairing(self, request).await
    }

    async fn submit_channel_pairing(
        &self,
        request: crate::channel::api::SubmitChannelPairingRequest,
    ) -> anyhow::Result<crate::channel::snapshot::ChannelPairingSnapshot> {
        RuntimeArchitecture::submit_channel_pairing(self, request).await
    }

    async fn list_channel_pairing_challenges(
        &self,
        adapter_id: Option<&str>,
        limit: usize,
    ) -> anyhow::Result<Vec<crate::channel::snapshot::ChannelPairingSnapshot>> {
        RuntimeArchitecture::list_channel_pairing_challenges(self, adapter_id, limit).await
    }

    async fn submit_channel_ingress(
        &self,
        request: crate::channel::api::ChannelIngressRequest,
    ) -> anyhow::Result<ChannelIngressWorkflowStep> {
        RuntimeArchitecture::submit_channel_ingress(self, request).await
    }

    async fn upsert_feishu_channel_config(
        &self,
        config: FeishuChannelConfig,
    ) -> anyhow::Result<FeishuChannelConfig> {
        RuntimeArchitecture::upsert_feishu_channel_config(self, config).await
    }

    async fn submit_feishu_callback_ingress(
        &self,
        request: crate::channel::api::FeishuCallbackIngressRequest,
        verifier: &(dyn FeishuCallbackVerifierPort + Send + Sync),
    ) -> anyhow::Result<FeishuCallbackIngressWorkflowStep> {
        RuntimeArchitecture::submit_feishu_callback_ingress(self, request, verifier).await
    }

    async fn run_feishu_transport_check(
        &self,
        request: crate::channel::api::FeishuTransportCheckRequest,
    ) -> anyhow::Result<FeishuTransportCheckSnapshot> {
        RuntimeArchitecture::run_feishu_transport_check(self, request).await
    }

    async fn list_channel_identity_bindings(
        &self,
        adapter_id: Option<&str>,
    ) -> anyhow::Result<Vec<ChannelIdentityBindingSnapshot>> {
        RuntimeArchitecture::list_channel_identity_bindings(self, adapter_id).await
    }

    async fn approve_channel_binding(
        &self,
        request: crate::channel::api::ChannelBindingReviewRequest,
    ) -> anyhow::Result<ChannelBindingDecisionSnapshot> {
        RuntimeArchitecture::approve_channel_binding(self, request).await
    }

    async fn reject_channel_binding(
        &self,
        request: crate::channel::api::ChannelBindingReviewRequest,
    ) -> anyhow::Result<ChannelBindingDecisionSnapshot> {
        RuntimeArchitecture::reject_channel_binding(self, request).await
    }

    async fn reset_channel_identity_binding(
        &self,
        binding_id: &str,
        reason: String,
        operator_id: String,
    ) -> anyhow::Result<Option<ChannelIdentityBindingSnapshot>> {
        RuntimeArchitecture::reset_channel_identity_binding(self, binding_id, reason, operator_id)
            .await
    }

    async fn reset_channel_thread_binding(
        &self,
        binding_id: &str,
        reason: String,
        operator_id: String,
    ) -> anyhow::Result<Option<ChannelThreadBindingSnapshot>> {
        RuntimeArchitecture::reset_channel_thread_binding(self, binding_id, reason, operator_id)
            .await
    }

    async fn rebind_channel_thread(
        &self,
        binding_id: &str,
        session_id: &str,
        workspace_id: String,
        reason: String,
        operator_id: String,
    ) -> anyhow::Result<Option<ChannelThreadBindingSnapshot>> {
        RuntimeArchitecture::rebind_channel_thread(
            self,
            binding_id,
            session_id,
            workspace_id,
            reason,
            operator_id,
        )
        .await
    }

    async fn list_channel_thread_bindings(
        &self,
        adapter_id: Option<&str>,
    ) -> anyhow::Result<Vec<ChannelThreadBindingSnapshot>> {
        RuntimeArchitecture::list_channel_thread_bindings(self, adapter_id).await
    }

    async fn list_channel_binding_decisions(
        &self,
        adapter_id: Option<&str>,
        limit: usize,
    ) -> anyhow::Result<Vec<ChannelBindingDecisionSnapshot>> {
        RuntimeArchitecture::list_channel_binding_decisions(self, adapter_id, limit).await
    }

    async fn list_channel_ingress_diagnostics(
        &self,
        adapter_id: Option<&str>,
        limit: usize,
    ) -> anyhow::Result<Vec<ChannelIngressDiagnosticSnapshot>> {
        RuntimeArchitecture::list_channel_ingress_diagnostics(self, adapter_id, limit).await
    }

    async fn queue_channel_assistant_response(
        &self,
        task_id: &str,
        payload_json: String,
    ) -> anyhow::Result<QueuedChannelDeliverySnapshot> {
        RuntimeArchitecture::queue_channel_assistant_response(self, task_id, payload_json).await
    }

    async fn queue_delegated_channel_response(
        &self,
        session_id: &str,
        workspace_id: String,
        delegation_scope_id: String,
        body_text: String,
    ) -> anyhow::Result<QueuedChannelDeliverySnapshot> {
        RuntimeArchitecture::queue_delegated_channel_response(
            self,
            session_id,
            workspace_id,
            delegation_scope_id,
            body_text,
        )
        .await
    }
    async fn queue_channel_assistant_response_for_thread(
        &self,
        thread_binding_id: &str,
        payload_json: String,
    ) -> anyhow::Result<QueuedChannelDeliverySnapshot> {
        RuntimeArchitecture::queue_channel_assistant_response_for_thread(
            self,
            thread_binding_id,
            payload_json,
        )
        .await
    }

    async fn record_channel_stream_finalized_delivery(
        &self,
        task_id: zen_agent_domain::TaskId,
        evidence: zen_agent_domain::ChannelPromptEvidenceRecordedPayload,
        assistant_text: String,
        adapter_payload_hash: String,
    ) -> anyhow::Result<Option<QueuedChannelDeliverySnapshot>> {
        RuntimeArchitecture::record_channel_stream_finalized_delivery(
            self,
            task_id,
            evidence,
            assistant_text,
            adapter_payload_hash,
        )
        .await
    }

    async fn queue_channel_task_completion_delivery(
        &self,
        task_id: zen_agent_domain::TaskId,
        evidence: zen_agent_domain::ChannelPromptEvidenceRecordedPayload,
        assistant_text: String,
    ) -> anyhow::Result<Option<QueuedChannelDeliverySnapshot>> {
        RuntimeArchitecture::queue_channel_task_completion_delivery(
            self,
            task_id,
            evidence,
            assistant_text,
        )
        .await
    }

    async fn queue_channel_stream_fallback_delivery(
        &self,
        task_id: zen_agent_domain::TaskId,
        evidence: zen_agent_domain::ChannelPromptEvidenceRecordedPayload,
        assistant_text: String,
        reason_code: String,
    ) -> anyhow::Result<Option<QueuedChannelDeliverySnapshot>> {
        RuntimeArchitecture::queue_channel_stream_fallback_delivery(
            self,
            task_id,
            evidence,
            assistant_text,
            reason_code,
        )
        .await
    }

    async fn run_channel_stream_supervisor(
        &self,
        input: ChannelStreamSupervisorInput,
    ) -> anyhow::Result<ChannelStreamSupervisorOutcome> {
        RuntimeArchitecture::run_channel_stream_supervisor(self, input).await
    }

    async fn list_channel_delivery_attempts(
        &self,
        limit: usize,
    ) -> anyhow::Result<Vec<ChannelDeliveryAttemptSnapshot>> {
        RuntimeArchitecture::list_channel_delivery_attempts(self, limit).await
    }

    async fn tick_channel_delivery(
        &self,
        limit: usize,
    ) -> anyhow::Result<ChannelDeliveryTickResult> {
        RuntimeArchitecture::tick_channel_delivery(self, limit).await
    }

    async fn tick_channel_delivery_under_worker_lease(
        &self,
        holder_id: String,
        ttl: Duration,
        limit: usize,
        adapter_ids: Vec<String>,
    ) -> anyhow::Result<ChannelDeliveryWorkerStatusSnapshot> {
        RuntimeArchitecture::tick_channel_delivery_under_worker_lease(
            self,
            holder_id,
            ttl,
            limit,
            adapter_ids,
        )
        .await
    }

    async fn inspect_channel_delivery_worker_status(
        &self,
        enabled: bool,
        holder_id: &str,
    ) -> anyhow::Result<ChannelDeliveryWorkerStatusSnapshot> {
        RuntimeArchitecture::inspect_channel_delivery_worker_status(self, enabled, holder_id).await
    }

    async fn release_channel_delivery_worker_lease(&self, holder_id: String) -> anyhow::Result<()> {
        RuntimeArchitecture::release_channel_delivery_worker_lease(self, holder_id).await
    }

    async fn tick_channel_transport_delivery(
        &self,
        adapter_id: &str,
        limit: usize,
    ) -> anyhow::Result<ChannelDeliveryTickResult> {
        RuntimeArchitecture::tick_channel_transport_delivery(self, adapter_id, limit).await
    }

    async fn tick_feishu_delivery(
        &self,
        adapter_id: &str,
        limit: usize,
    ) -> anyhow::Result<ChannelDeliveryTickResult> {
        RuntimeArchitecture::tick_feishu_delivery(self, adapter_id, limit).await
    }
}

#[async_trait]
impl ChannelIngressPromptSubmitExecutionPort for RuntimeArchitecture {
    async fn resolve_channel_ingress_skill_attachments(
        &self,
        session: &zen_agent_domain::SessionRecord,
        skill_names: &[String],
    ) -> anyhow::Result<SkillAttachmentResolution> {
        self.services
            .extensions
            .resolve_effective_turn_skill_attachments(session, skill_names)
            .await
    }

    async fn execute_channel_ingress_prepared_submit(
        &self,
        input: PreparedSubmitForSessionInput,
    ) -> anyhow::Result<SubmitPromptResult> {
        RuntimeArchitecture::execute_prepared_submit_for_session(self, self, input).await
    }

    async fn fire_channel_ingress_watch_triggers(
        &self,
        channel_adapter_id: &str,
        external_thread_id: &str,
        external_message_id: &str,
        now: time::OffsetDateTime,
    ) -> anyhow::Result<()> {
        self.fire_channel_message_watch_triggers(
            channel_adapter_id,
            external_thread_id,
            external_message_id,
            now,
        )
        .await?;
        Ok(())
    }
}

#[async_trait]
impl GatewayPromptSubmitExecutionPort for RuntimeArchitecture {
    async fn resolve_gateway_skill_attachments(
        &self,
        session: &zen_agent_domain::SessionRecord,
        skill_names: &[String],
    ) -> anyhow::Result<SkillAttachmentResolution> {
        self.services
            .extensions
            .resolve_effective_turn_skill_attachments(session, skill_names)
            .await
    }

    async fn execute_gateway_prepared_submit(
        &self,
        input: PreparedSubmitForSessionInput,
    ) -> anyhow::Result<SubmitPromptResult> {
        RuntimeArchitecture::execute_prepared_submit_for_session(self, self, input).await
    }
}

#[async_trait]
impl ChannelIngressPromptSubmitRunner for RuntimeArchitecture {
    async fn execute_channel_ingress_prompt_submit(
        &self,
        prepared: ChannelIngressPromptSubmit,
    ) -> anyhow::Result<ChannelIngressResult> {
        self.channel_service()
            .execute_channel_ingress_prompt_submit(self, prepared)
            .await
    }
}
