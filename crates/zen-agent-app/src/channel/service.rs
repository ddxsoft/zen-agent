use std::fmt;

use anyhow::Result;
use async_trait::async_trait;
use time::Duration;
use zen_agent_domain::{ChannelPromptEvidenceRecordedPayload, FeishuChannelConfig, TaskId};
use zen_agent_ports::FeishuCallbackVerifierPort;

use crate::{
    app::services::channel::{
        ChannelIngressPromptSubmit, ChannelIngressWorkflowStep, ChannelTransportPollWorkflow,
        FeishuCallbackIngressWorkflowStep,
    },
    channel::api::{
        ChannelBindingReviewRequest, ChannelIngressRequest, ChannelIngressResult,
        ConfigureChannelDeliveryGovernanceRequest, ConfigureChannelImControlsRequest,
        ConfigureChannelPairingRequest, FeishuCallbackIngressRequest, FeishuCallbackIngressResult,
        FeishuTransportCheckRequest, GatewaySubmitPromptResult, SubmitChannelPairingRequest,
    },
    channel::ingress_facade::{
        validate_submit_ingress_request, SubmitIngressRequest, SubmitIngressResult,
        SubmitIngressValidationError, ValidatedSubmitIngressRequest,
    },
    channel::snapshot::{
        ChannelBindingDecisionSnapshot, ChannelDeliveryAttemptSnapshot, ChannelDeliveryTickResult,
        ChannelDeliveryWorkerStatusSnapshot, ChannelIdentityBindingSnapshot,
        ChannelIngressDiagnosticSnapshot, ChannelPairingSnapshot, ChannelSnapshot,
        ChannelThreadBindingSnapshot, ChannelTraceListItemSnapshot, ChannelTraceSnapshot,
        ChannelTransportPollSnapshot, ChannelTransportTestSnapshot, FeishuTransportCheckSnapshot,
        QueuedChannelDeliverySnapshot,
    },
    channel::workflow::{feishu_callback as feishu_callback_workflow, stream as stream_workflow},
};

#[derive(Debug)]
pub enum SubmitIngressError {
    Validation(SubmitIngressValidationError),
    Delegated(anyhow::Error),
}

impl fmt::Display for SubmitIngressError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Validation(error) => error.fmt(formatter),
            Self::Delegated(error) => error.fmt(formatter),
        }
    }
}

impl std::error::Error for SubmitIngressError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Validation(error) => Some(error),
            Self::Delegated(error) => Some(error.as_ref()),
        }
    }
}

#[async_trait]
pub(crate) trait ChannelRuntimeBoundary: Send + Sync {
    async fn submit_gateway_prompt(
        &self,
        gateway_name: String,
        external_thread_id: String,
        prompt_text: String,
        skill_names: Vec<String>,
    ) -> Result<GatewaySubmitPromptResult>;
    async fn ensure_builtin_channel_seeds(&self) -> Result<Vec<ChannelSnapshot>>;
    async fn list_channels(&self) -> Result<Vec<ChannelSnapshot>>;
    async fn inspect_channel_trace(&self, channel_trace_id: &str) -> Result<ChannelTraceSnapshot>;
    async fn list_channel_traces(
        &self,
        adapter_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<ChannelTraceListItemSnapshot>>;
    async fn set_channel_enabled_for_actor(
        &self,
        actor: &zen_agent_domain::ActorContext,
        adapter_id: &str,
        enabled: bool,
    ) -> Result<ChannelSnapshot>;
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
    ) -> Result<ChannelTransportPollWorkflow>;
    #[allow(dead_code)] // channel governance control plane surface
    async fn configure_channel_delivery_governance(
        &self,
        request: ConfigureChannelDeliveryGovernanceRequest,
    ) -> Result<zen_agent_domain::ChannelDeliveryGovernancePolicy>;
    async fn configure_channel_im_controls(
        &self,
        request: ConfigureChannelImControlsRequest,
    ) -> Result<ChannelSnapshot>;
    async fn configure_channel_pairing(
        &self,
        request: ConfigureChannelPairingRequest,
    ) -> Result<ChannelSnapshot>;
    async fn submit_channel_pairing(
        &self,
        request: SubmitChannelPairingRequest,
    ) -> Result<ChannelPairingSnapshot>;
    async fn list_channel_pairing_challenges(
        &self,
        adapter_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<ChannelPairingSnapshot>>;
    async fn submit_channel_ingress(
        &self,
        request: ChannelIngressRequest,
    ) -> Result<ChannelIngressWorkflowStep>;
    async fn upsert_feishu_channel_config(
        &self,
        config: FeishuChannelConfig,
    ) -> Result<FeishuChannelConfig>;
    async fn submit_feishu_callback_ingress(
        &self,
        request: FeishuCallbackIngressRequest,
        verifier: &(dyn FeishuCallbackVerifierPort + Send + Sync),
    ) -> Result<FeishuCallbackIngressWorkflowStep>;
    async fn run_feishu_transport_check(
        &self,
        request: FeishuTransportCheckRequest,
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
        adapter_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<ChannelBindingDecisionSnapshot>>;
    async fn list_channel_ingress_diagnostics(
        &self,
        adapter_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<ChannelIngressDiagnosticSnapshot>>;
    async fn queue_channel_assistant_response(
        &self,
        task_id: &str,
        payload_json: String,
    ) -> Result<QueuedChannelDeliverySnapshot>;
    async fn queue_delegated_channel_response(
        &self,
        session_id: &str,
        workspace_id: String,
        delegation_scope_id: String,
        body_text: String,
    ) -> Result<QueuedChannelDeliverySnapshot>;
    async fn queue_channel_assistant_response_for_thread(
        &self,
        thread_binding_id: &str,
        payload_json: String,
    ) -> Result<QueuedChannelDeliverySnapshot>;
    async fn record_channel_stream_finalized_delivery(
        &self,
        task_id: TaskId,
        evidence: ChannelPromptEvidenceRecordedPayload,
        assistant_text: String,
        adapter_payload_hash: String,
    ) -> Result<Option<QueuedChannelDeliverySnapshot>>;
    async fn queue_channel_task_completion_delivery(
        &self,
        task_id: TaskId,
        evidence: ChannelPromptEvidenceRecordedPayload,
        assistant_text: String,
    ) -> Result<Option<QueuedChannelDeliverySnapshot>>;
    async fn queue_channel_stream_fallback_delivery(
        &self,
        task_id: TaskId,
        evidence: ChannelPromptEvidenceRecordedPayload,
        assistant_text: String,
        reason_code: String,
    ) -> Result<Option<QueuedChannelDeliverySnapshot>>;
    async fn run_channel_stream_supervisor(
        &self,
        input: stream_workflow::ChannelStreamSupervisorInput,
    ) -> Result<stream_workflow::ChannelStreamSupervisorOutcome>;
    async fn list_channel_delivery_attempts(
        &self,
        limit: usize,
    ) -> Result<Vec<ChannelDeliveryAttemptSnapshot>>;
    async fn tick_channel_delivery(&self, limit: usize) -> Result<ChannelDeliveryTickResult>;
    async fn tick_channel_delivery_under_worker_lease(
        &self,
        holder_id: String,
        ttl: Duration,
        limit: usize,
        adapter_ids: Vec<String>,
    ) -> Result<ChannelDeliveryWorkerStatusSnapshot>;
    async fn inspect_channel_delivery_worker_status(
        &self,
        enabled: bool,
        holder_id: &str,
    ) -> Result<ChannelDeliveryWorkerStatusSnapshot>;
    async fn release_channel_delivery_worker_lease(&self, holder_id: String) -> Result<()>;
    async fn tick_channel_transport_delivery(
        &self,
        adapter_id: &str,
        limit: usize,
    ) -> Result<ChannelDeliveryTickResult>;
    async fn tick_feishu_delivery(
        &self,
        adapter_id: &str,
        limit: usize,
    ) -> Result<ChannelDeliveryTickResult>;
}

#[async_trait]
pub(crate) trait ChannelIngressPromptSubmitRunner: Send + Sync {
    async fn execute_channel_ingress_prompt_submit(
        &self,
        prepared: ChannelIngressPromptSubmit,
    ) -> Result<ChannelIngressResult>;
}

#[derive(Clone, Copy)]
pub struct ChannelAppService<'a> {
    runtime: &'a dyn ChannelRuntimeBoundary,
    prompt_submit_runner: &'a dyn ChannelIngressPromptSubmitRunner,
}

impl<'a> ChannelAppService<'a> {
    pub(crate) fn new(
        runtime: &'a dyn ChannelRuntimeBoundary,
        prompt_submit_runner: &'a dyn ChannelIngressPromptSubmitRunner,
    ) -> Self {
        Self {
            runtime,
            prompt_submit_runner,
        }
    }

    pub async fn submit_ingress(
        &self,
        request: SubmitIngressRequest,
    ) -> std::result::Result<SubmitIngressResult, SubmitIngressError> {
        let request =
            validate_submit_ingress_request(request).map_err(SubmitIngressError::Validation)?;
        match request {
            ValidatedSubmitIngressRequest::Gateway(request) => self
                .submit_gateway_prompt(
                    request.gateway_name,
                    request.external_thread_id,
                    request.prompt_text,
                    request.skill_names,
                )
                .await
                .map(SubmitIngressResult::Gateway)
                .map_err(SubmitIngressError::Delegated),
            ValidatedSubmitIngressRequest::Channel(request) => self
                .submit_channel_ingress(request)
                .await
                .map(SubmitIngressResult::Channel)
                .map_err(SubmitIngressError::Delegated),
        }
    }

    pub async fn submit_gateway_prompt(
        &self,
        gateway_name: String,
        external_thread_id: String,
        prompt_text: String,
        skill_names: Vec<String>,
    ) -> Result<GatewaySubmitPromptResult> {
        self.runtime
            .submit_gateway_prompt(gateway_name, external_thread_id, prompt_text, skill_names)
            .await
    }

    pub async fn ensure_builtin_channel_seeds(&self) -> Result<Vec<ChannelSnapshot>> {
        self.runtime.ensure_builtin_channel_seeds().await
    }

    pub async fn list_channels(&self) -> Result<Vec<ChannelSnapshot>> {
        self.runtime.list_channels().await
    }

    pub async fn inspect_channel_trace(
        &self,
        channel_trace_id: &str,
    ) -> Result<ChannelTraceSnapshot> {
        self.runtime.inspect_channel_trace(channel_trace_id).await
    }

    pub async fn list_channel_traces(
        &self,
        adapter_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<ChannelTraceListItemSnapshot>> {
        self.runtime.list_channel_traces(adapter_id, limit).await
    }

    pub async fn set_channel_enabled_for_actor(
        &self,
        actor: &zen_agent_domain::ActorContext,
        adapter_id: &str,
        enabled: bool,
    ) -> Result<ChannelSnapshot> {
        self.runtime
            .set_channel_enabled_for_actor(actor, adapter_id, enabled)
            .await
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
        let workflow = self
            .runtime
            .poll_channel_transport(adapter_id, cursor, limit)
            .await?;
        for prepared in workflow.prompt_submits {
            let _ = self
                .prompt_submit_runner
                .execute_channel_ingress_prompt_submit(prepared)
                .await?;
        }
        Ok(workflow.snapshot)
    }

    pub async fn configure_channel_im_controls(
        &self,
        request: ConfigureChannelImControlsRequest,
    ) -> Result<ChannelSnapshot> {
        self.runtime.configure_channel_im_controls(request).await
    }

    pub async fn configure_channel_pairing(
        &self,
        request: ConfigureChannelPairingRequest,
    ) -> Result<ChannelSnapshot> {
        self.runtime.configure_channel_pairing(request).await
    }

    pub async fn submit_channel_pairing(
        &self,
        request: SubmitChannelPairingRequest,
    ) -> Result<ChannelPairingSnapshot> {
        self.runtime.submit_channel_pairing(request).await
    }

    pub async fn list_channel_pairing_challenges(
        &self,
        adapter_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<ChannelPairingSnapshot>> {
        self.runtime
            .list_channel_pairing_challenges(adapter_id, limit)
            .await
    }

    pub async fn submit_channel_ingress(
        &self,
        request: ChannelIngressRequest,
    ) -> Result<ChannelIngressResult> {
        match self.runtime.submit_channel_ingress(request).await? {
            ChannelIngressWorkflowStep::Complete(result) => Ok(result),
            ChannelIngressWorkflowStep::SubmitPrompt(prepared) => {
                self.prompt_submit_runner
                    .execute_channel_ingress_prompt_submit(prepared)
                    .await
            }
        }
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
        V: FeishuCallbackVerifierPort,
    {
        match self
            .runtime
            .submit_feishu_callback_ingress(request, verifier)
            .await?
        {
            FeishuCallbackIngressWorkflowStep::Complete(result) => Ok(result),
            FeishuCallbackIngressWorkflowStep::SubmitApproval(_, _) => Err(anyhow::anyhow!("approval.card.runtime_required")),
            FeishuCallbackIngressWorkflowStep::SubmitPrompt(prepared) => {
                let result = self
                    .prompt_submit_runner
                    .execute_channel_ingress_prompt_submit(prepared)
                    .await?;
                Ok(feishu_callback_workflow::accepted_from_ingress(result))
            }
            FeishuCallbackIngressWorkflowStep::SubmitIngress(request) => {
                let result = self
                    .submit_ingress(SubmitIngressRequest {
                        ingress_kind: "channel".to_owned(),
                        adapter_id: request.adapter_id,
                        external_message_id: Some(request.external_message_id),
                        external_thread_id: request.external_thread_id,
                        external_user_id: Some(request.external_user_id),
                        text: request.text,
                        attachments_json: Some(request.attachments_json),
                        skill_names: request.skill_names,
                    })
                    .await
                    .map_err(anyhow::Error::new)?;
                let SubmitIngressResult::Channel(result) = result else {
                    return Err(anyhow::anyhow!(
                        "verified Feishu callback returned non-channel ingress result"
                    ));
                };
                Ok(feishu_callback_workflow::accepted_from_ingress(result))
            }
        }
    }

    pub async fn run_feishu_transport_check(
        &self,
        request: FeishuTransportCheckRequest,
    ) -> Result<FeishuTransportCheckSnapshot> {
        self.runtime.run_feishu_transport_check(request).await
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
        adapter_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<ChannelBindingDecisionSnapshot>> {
        self.runtime
            .list_channel_binding_decisions(adapter_id, limit)
            .await
    }

    pub async fn list_channel_ingress_diagnostics(
        &self,
        adapter_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<ChannelIngressDiagnosticSnapshot>> {
        self.runtime
            .list_channel_ingress_diagnostics(adapter_id, limit)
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

    pub async fn queue_delegated_channel_response(
        &self,
        session_id: &str,
        workspace_id: String,
        delegation_scope_id: String,
        body_text: String,
    ) -> Result<QueuedChannelDeliverySnapshot> {
        self.runtime
            .queue_delegated_channel_response(
                session_id,
                workspace_id,
                delegation_scope_id,
                body_text,
            )
            .await
    }
    pub async fn queue_channel_assistant_response_for_thread(
        &self,
        thread_binding_id: &str,
        payload_json: String,
    ) -> Result<QueuedChannelDeliverySnapshot> {
        self.runtime
            .queue_channel_assistant_response_for_thread(thread_binding_id, payload_json)
            .await
    }

    pub async fn record_channel_stream_finalized_delivery(
        &self,
        task_id: TaskId,
        evidence: ChannelPromptEvidenceRecordedPayload,
        assistant_text: String,
        adapter_payload_hash: String,
    ) -> Result<Option<QueuedChannelDeliverySnapshot>> {
        self.runtime
            .record_channel_stream_finalized_delivery(
                task_id,
                evidence,
                assistant_text,
                adapter_payload_hash,
            )
            .await
    }

    pub async fn queue_channel_task_completion_delivery(
        &self,
        task_id: TaskId,
        evidence: ChannelPromptEvidenceRecordedPayload,
        assistant_text: String,
    ) -> Result<Option<QueuedChannelDeliverySnapshot>> {
        self.runtime
            .queue_channel_task_completion_delivery(task_id, evidence, assistant_text)
            .await
    }

    pub async fn queue_channel_stream_fallback_delivery(
        &self,
        task_id: TaskId,
        evidence: ChannelPromptEvidenceRecordedPayload,
        assistant_text: String,
        reason_code: String,
    ) -> Result<Option<QueuedChannelDeliverySnapshot>> {
        self.runtime
            .queue_channel_stream_fallback_delivery(task_id, evidence, assistant_text, reason_code)
            .await
    }

    pub async fn run_channel_stream_supervisor(
        &self,
        input: stream_workflow::ChannelStreamSupervisorInput,
    ) -> Result<stream_workflow::ChannelStreamSupervisorOutcome> {
        self.runtime.run_channel_stream_supervisor(input).await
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

    pub async fn tick_channel_delivery_under_worker_lease(
        &self,
        holder_id: String,
        ttl: Duration,
        limit: usize,
        adapter_ids: Vec<String>,
    ) -> Result<ChannelDeliveryWorkerStatusSnapshot> {
        self.runtime
            .tick_channel_delivery_under_worker_lease(holder_id, ttl, limit, adapter_ids)
            .await
    }

    pub async fn inspect_channel_delivery_worker_status(
        &self,
        enabled: bool,
        holder_id: &str,
    ) -> Result<ChannelDeliveryWorkerStatusSnapshot> {
        self.runtime
            .inspect_channel_delivery_worker_status(enabled, holder_id)
            .await
    }

    pub async fn release_channel_delivery_worker_lease(&self, holder_id: String) -> Result<()> {
        self.runtime
            .release_channel_delivery_worker_lease(holder_id)
            .await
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

    pub async fn tick_feishu_delivery(
        &self,
        adapter_id: &str,
        limit: usize,
    ) -> Result<ChannelDeliveryTickResult> {
        self.runtime.tick_feishu_delivery(adapter_id, limit).await
    }
}
