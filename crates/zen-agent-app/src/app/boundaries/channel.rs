use async_trait::async_trait;
use zen_agent_domain::FeishuChannelConfig;
use zen_agent_ports::{FeishuCallbackVerifierPort, FeishuOutboundTransportPort};

use crate::{
    app::{
        composition::RuntimeArchitecture,
        core_types::{PreparedSubmitForSessionInput, PromptExecutionMode},
        services::channel::{
            ChannelIngressPromptSubmit, ChannelIngressWorkflowStep, ChannelTransportPollWorkflow,
            FeishuCallbackIngressWorkflowStep,
        },
    },
    channel::{
        api::ChannelIngressResult,
        service::{ChannelIngressPromptSubmitRunner, ChannelRuntimeBoundary},
        snapshot::{
            ChannelBindingDecisionSnapshot, ChannelDeliveryAttemptSnapshot,
            ChannelDeliveryTickResult, ChannelIdentityBindingSnapshot,
            ChannelIngressDiagnosticSnapshot, ChannelSnapshot, ChannelThreadBindingSnapshot,
            ChannelTransportTestSnapshot, FeishuTransportCheckSnapshot,
            QueuedChannelDeliverySnapshot,
        },
    },
};

#[async_trait]
impl ChannelRuntimeBoundary for RuntimeArchitecture {
    async fn ensure_builtin_channel_seeds(&self) -> anyhow::Result<Vec<ChannelSnapshot>> {
        RuntimeArchitecture::ensure_builtin_channel_seeds(self).await
    }

    async fn list_channels(&self) -> anyhow::Result<Vec<ChannelSnapshot>> {
        RuntimeArchitecture::list_channels(self).await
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
        transport: &(dyn FeishuOutboundTransportPort + Send + Sync),
    ) -> anyhow::Result<FeishuTransportCheckSnapshot> {
        RuntimeArchitecture::run_feishu_transport_check(self, request, transport).await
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
        adapter_id: &str,
        limit: usize,
    ) -> anyhow::Result<Vec<ChannelBindingDecisionSnapshot>> {
        RuntimeArchitecture::list_channel_binding_decisions(self, Some(adapter_id), limit).await
    }

    async fn list_channel_ingress_diagnostics(
        &self,
        adapter_id: &str,
        limit: usize,
    ) -> anyhow::Result<Vec<ChannelIngressDiagnosticSnapshot>> {
        RuntimeArchitecture::list_channel_ingress_diagnostics(self, Some(adapter_id), limit).await
    }

    async fn queue_channel_assistant_response(
        &self,
        task_id: &str,
        payload_json: String,
    ) -> anyhow::Result<QueuedChannelDeliverySnapshot> {
        RuntimeArchitecture::queue_channel_assistant_response(self, task_id, payload_json).await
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
        transport: &(dyn FeishuOutboundTransportPort + Send + Sync),
    ) -> anyhow::Result<ChannelDeliveryTickResult> {
        RuntimeArchitecture::tick_feishu_delivery(self, adapter_id, limit, transport).await
    }
}

#[async_trait]
impl ChannelIngressPromptSubmitRunner for RuntimeArchitecture {
    async fn execute_channel_ingress_prompt_submit(
        &self,
        prepared: ChannelIngressPromptSubmit,
    ) -> anyhow::Result<ChannelIngressResult> {
        let skill_resolution = self
            .resolve_skill_attachments(&prepared.session.workspace_id, &prepared.skill_names)
            .await?;
        let result = RuntimeArchitecture::execute_prepared_submit_for_session(
            self,
            self,
            PreparedSubmitForSessionInput {
                session: prepared.session,
                prompt_text: prepared.prompt_text,
                skill_resolution,
                gateway_ingress: Some(prepared.gateway_ingress),
                channel_evidence: Some(prepared.channel_evidence),
                prompt_mode: PromptExecutionMode::Normal,
            },
        )
        .await?;
        self.fire_channel_message_watch_triggers(
            &prepared.trigger_adapter_id,
            &prepared.trigger_external_thread_id,
            &prepared.trigger_external_message_id,
            time::OffsetDateTime::now_utc(),
        )
        .await?;

        Ok(ChannelIngressResult {
            session_id: result.session_id,
            task_id: result.task_id,
            task_lifecycle_state: result.task_lifecycle_state,
            created_session: false,
            duplicate_ingress: false,
            binding_state: "ACTIVE".to_owned(),
            binding_decision_id: prepared.binding_decision_id,
            ingress_diagnostic_id: Some(prepared.ingress_diagnostic_id),
            duplicate_reason: None,
        })
    }
}
