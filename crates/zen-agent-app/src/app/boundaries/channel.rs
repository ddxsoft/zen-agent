use async_trait::async_trait;
use zen_agent_domain::{ChannelDeliveryGovernancePolicy, FeishuChannelConfig};
use zen_agent_ports::FeishuCallbackVerifierPort;

use crate::{
    app::{
        core_types::PreparedSubmitForSessionInput,
        services::channel::{
            ChannelIngressPromptSubmit, ChannelIngressPromptSubmitExecutionPort,
            ChannelIngressWorkflowStep, FeishuCallbackIngressWorkflowStep,
            GatewayPromptSubmitExecutionPort,
        },
    },
    channel::{
        api::{ChannelIngressResult, ConfigureChannelDeliveryGovernanceRequest},
        service::{ChannelIngressPromptSubmitRunner, ChannelRuntimeBoundary},
        snapshot::{
            ChannelDeliveryTickResult, FeishuTransportCheckSnapshot, QueuedChannelDeliverySnapshot,
        },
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

    async fn configure_channel_delivery_governance(
        &self,
        request: ConfigureChannelDeliveryGovernanceRequest,
    ) -> anyhow::Result<ChannelDeliveryGovernancePolicy> {
        RuntimeArchitecture::configure_channel_delivery_governance(self, request).await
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
