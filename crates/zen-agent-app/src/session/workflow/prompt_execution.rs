use zen_agent_domain::{
    ChannelPromptEvidenceRecordedPayload, GatewayIngressReceivedPayload, PromptGuardSourceKind,
    UserPromptSubmittedPayload,
};

use crate::{
    app::core_types::{ChannelPromptEvidenceInput, GatewayIngressContext, PromptExecutionMode},
    channel::snapshot::ChannelPromptEvidenceSnapshot,
};

pub(crate) struct PromptExecutionWorkflow;

impl PromptExecutionWorkflow {
    pub(crate) fn prompt_guard_source_kind(
        has_channel_evidence: bool,
        prompt_mode: PromptExecutionMode,
    ) -> PromptGuardSourceKind {
        if has_channel_evidence {
            PromptGuardSourceKind::ChannelIngress
        } else if prompt_mode == PromptExecutionMode::DraftOnlyNoTools {
            PromptGuardSourceKind::ScheduledAutomationPrompt
        } else {
            PromptGuardSourceKind::UserPrompt
        }
    }

    pub(crate) fn channel_prompt_evidence_snapshot(
        task_id: String,
        input: &ChannelPromptEvidenceInput,
    ) -> ChannelPromptEvidenceSnapshot {
        ChannelPromptEvidenceSnapshot {
            task_id,
            adapter_id: input.adapter_id.clone(),
            channel_kind: input.channel_kind.clone(),
            risk_class: input.risk_class.clone(),
            external_message_id: input.external_message_id.clone(),
            external_thread_id: input.external_thread_id.clone(),
            external_user_id: input.external_user_id.clone(),
            identity_binding_id: input.identity_binding_id.clone(),
            thread_binding_id: input.thread_binding_id.clone(),
            binding_state: input.binding_state.clone(),
            attachment_skipped_reason: input.attachment_skipped_reason.clone(),
            ingress_diagnostic_id: input.ingress_diagnostic_id.clone(),
            source_ingress_event_id: input.source_ingress_event_id.clone(),
        }
    }

    pub(crate) fn channel_prompt_evidence_recorded_payload(
        snapshot: &ChannelPromptEvidenceSnapshot,
    ) -> ChannelPromptEvidenceRecordedPayload {
        ChannelPromptEvidenceRecordedPayload {
            task_id: snapshot.task_id.clone(),
            adapter_id: snapshot.adapter_id.clone(),
            channel_kind: snapshot.channel_kind.clone(),
            risk_class: snapshot.risk_class.clone(),
            external_message_id: snapshot.external_message_id.clone(),
            external_thread_id: snapshot.external_thread_id.clone(),
            external_user_id: snapshot.external_user_id.clone(),
            identity_binding_id: snapshot.identity_binding_id.clone(),
            thread_binding_id: snapshot.thread_binding_id.clone(),
            binding_state: snapshot.binding_state.clone(),
            attachment_skipped_reason: snapshot.attachment_skipped_reason.clone(),
            ingress_diagnostic_id: snapshot.ingress_diagnostic_id.clone(),
            source_ingress_event_id: snapshot.source_ingress_event_id.clone(),
        }
    }

    pub(crate) fn gateway_ingress_received_payload(
        session_id: String,
        task_id: String,
        input: &GatewayIngressContext,
    ) -> GatewayIngressReceivedPayload {
        GatewayIngressReceivedPayload {
            gateway_name: input.gateway_name.clone(),
            external_thread_id: input.external_thread_id.clone(),
            session_id,
            task_id,
            binding_state: input.binding_state.clone(),
        }
    }

    pub(crate) fn user_prompt_submitted_payload(prompt_text: String) -> UserPromptSubmittedPayload {
        UserPromptSubmittedPayload { prompt_text }
    }
}
