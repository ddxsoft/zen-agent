use std::sync::Arc;

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::{EmailChannelAdapter, FeishuChannelAdapter};
use zen_agent_domain::{
    Channel, ChannelBindingDecision, ChannelBindingDecisionId, ChannelBindingDecisionKind,
    ChannelCapability, ChannelDeliverySource, ChannelId, ChannelIdentityBinding,
    ChannelIdentityBindingId, ChannelIdentityBindingState, ChannelIngressDiagnostic,
    ChannelIngressDiagnosticId, ChannelKind, ChannelPromptEvidenceRecordedPayload,
    ChannelRiskClass, ChannelState, ChannelTaskDeliveryLink, ChannelTaskDeliveryLinkId,
    ChannelThreadBinding, ChannelThreadBindingId, ChannelThreadBindingState, DeliveryAttempt,
    DeliveryAttemptId, EgressEvent, EgressEventId, FeishuChannelConfig, IngressEvent,
    RuntimeEventRecord, SessionId, SessionLifecycleState, SessionRecord, TaskId,
    CHANNEL_DELIVERY_PURPOSE_TASK_COMPLETION_REPLY,
};
use zen_agent_ports::{
    ChannelAdapterPort, ChannelStorePort, ChannelTransportPort, ExtensionCatalogPort,
    FeishuCallbackVerifierPort, FeishuOutboundTransportPort, FeishuSendTextRequest,
    GatewayBindingStorePort,
};

use crate::shared::hashes::compute_payload_hash;
use crate::{
    app::{
        contracts::{
            AggregatedChannelDiagnosticsInput, ChannelDiagnosticsReader, ChannelSessionResolver,
            ChannelTaskReader, SessionChannelDiagnosticsInput, StewardshipChannelReader,
        },
        core_types::{
            ChannelPromptEvidenceInput, GatewayIngressContext, PreparedSubmitForSessionInput,
            PromptExecutionMode,
        },
    },
    channel::{
        api::{
            ChannelBindingReviewRequest, ChannelIngressRequest, ChannelIngressResult,
            FeishuCallbackIngressRequest, FeishuCallbackIngressResult, FeishuTransportCheckRequest,
            GatewaySubmitPromptResult,
        },
        snapshot::{
            ChannelBindingDecisionSnapshot, ChannelDeliveryAttemptSnapshot,
            ChannelDeliveryTickResult, ChannelIdentityBindingSnapshot,
            ChannelIngressDiagnosticSnapshot, ChannelSnapshot, ChannelThreadBindingSnapshot,
            ChannelTransportPollSnapshot, ChannelTransportTestSnapshot,
            FeishuTransportCheckSnapshot, QueuedChannelDeliverySnapshot,
        },
        workflow::{
            feishu_callback as feishu_callback_workflow,
            feishu_transport_check as feishu_transport_check_workflow,
        },
    },
    session::{api::SubmitPromptResult, workflow::skill_attachment::SkillAttachmentResolution},
    shared::{
        hashes::compute_channel_payload_hash,
        time::{format_optional_timestamp, format_rfc3339, parse_optional_rfc3339},
    },
    task::diagnostics::latest_channel_prompt_evidence,
};

#[derive(Clone)]
pub(crate) struct ChannelServiceDeps {
    pub gateway_bindings: Arc<dyn GatewayBindingStorePort>,
    pub channels: Arc<dyn ChannelStorePort>,
    pub sessions: Arc<dyn ChannelSessionResolver>,
    pub tasks: Arc<dyn ChannelTaskReader>,
    pub extension_catalog: Arc<dyn ExtensionCatalogPort>,
}

#[async_trait]
impl StewardshipChannelReader for ChannelService {
    async fn stewardship_channel_exists(&self, adapter_id: &str) -> Result<bool> {
        Ok(self
            .deps
            .channels
            .get_channel_by_adapter_id(adapter_id)
            .await?
            .is_some())
    }
}

#[derive(Clone)]
pub(crate) struct ChannelService {
    deps: ChannelServiceDeps,
}

#[derive(Debug, Clone)]
pub(crate) struct ChannelIngressPromptSubmit {
    pub session: SessionRecord,
    pub prompt_text: String,
    pub skill_names: Vec<String>,
    pub gateway_ingress: GatewayIngressContext,
    pub channel_evidence: ChannelPromptEvidenceInput,
    pub trigger_adapter_id: String,
    pub trigger_external_thread_id: String,
    pub trigger_external_message_id: String,
    pub binding_decision_id: Option<String>,
    pub ingress_diagnostic_id: String,
}

#[async_trait]
pub(crate) trait ChannelIngressPromptSubmitExecutionPort: Send + Sync {
    async fn resolve_channel_ingress_skill_attachments(
        &self,
        workspace_id: &str,
        skill_names: &[String],
    ) -> Result<SkillAttachmentResolution>;

    async fn execute_channel_ingress_prepared_submit(
        &self,
        input: PreparedSubmitForSessionInput,
    ) -> Result<SubmitPromptResult>;

    async fn fire_channel_ingress_watch_triggers(
        &self,
        channel_adapter_id: &str,
        external_thread_id: &str,
        external_message_id: &str,
        now: OffsetDateTime,
    ) -> Result<()>;
}

#[async_trait]
pub(crate) trait GatewayPromptSubmitExecutionPort: Send + Sync {
    async fn resolve_gateway_skill_attachments(
        &self,
        workspace_id: &str,
        skill_names: &[String],
    ) -> Result<SkillAttachmentResolution>;

    async fn execute_gateway_prepared_submit(
        &self,
        input: PreparedSubmitForSessionInput,
    ) -> Result<SubmitPromptResult>;
}

#[derive(Debug, Clone)]
pub(crate) enum ChannelIngressWorkflowStep {
    Complete(ChannelIngressResult),
    SubmitPrompt(ChannelIngressPromptSubmit),
}

#[derive(Debug, Clone)]
pub(crate) struct ChannelTransportPollWorkflow {
    pub snapshot: ChannelTransportPollSnapshot,
    pub prompt_submits: Vec<ChannelIngressPromptSubmit>,
}

#[derive(Debug, Clone)]
pub(crate) enum FeishuCallbackIngressWorkflowStep {
    Complete(FeishuCallbackIngressResult),
    SubmitPrompt(ChannelIngressPromptSubmit),
}

#[allow(dead_code)]
impl ChannelService {
    pub(crate) fn new(deps: ChannelServiceDeps) -> Self {
        Self { deps }
    }

    pub(crate) const fn service_name(&self) -> &'static str {
        "channel"
    }

    pub(crate) fn dependency_count(&self) -> usize {
        let _ = (
            &self.deps.gateway_bindings,
            &self.deps.channels,
            &self.deps.sessions,
            &self.deps.tasks,
            &self.deps.extension_catalog,
        );
        5
    }

    pub(crate) async fn submit_gateway_prompt<E>(
        &self,
        executor: &E,
        gateway_name: String,
        external_thread_id: String,
        prompt_text: String,
        skill_names: Vec<String>,
    ) -> Result<GatewaySubmitPromptResult>
    where
        E: GatewayPromptSubmitExecutionPort + ?Sized,
    {
        let Some(_gateway) = self
            .deps
            .extension_catalog
            .get_gateway(&gateway_name)
            .await?
        else {
            return Err(anyhow!("gateway not found"));
        };

        let existing_binding = self
            .deps
            .gateway_bindings
            .get_binding(&gateway_name, &external_thread_id)
            .await?;
        let (session, created_session, binding_state) = if let Some(binding) = existing_binding {
            let session_id = SessionId(Uuid::parse_str(&binding.session_id)?);
            let Some(session) = self.deps.sessions.get_channel_session(&session_id).await? else {
                return Err(anyhow!("gateway binding session not found"));
            };
            (session, false, "REUSED".to_owned())
        } else {
            let session = self.deps.sessions.create_channel_session().await?;
            self.deps
                .gateway_bindings
                .upsert_binding(zen_agent_domain::GatewaySessionBindingRecord::new(
                    Uuid::new_v4(),
                    gateway_name.clone(),
                    external_thread_id.clone(),
                    session.session_id.0.to_string(),
                    session.workspace_id.clone(),
                    OffsetDateTime::now_utc(),
                ))
                .await?;
            (session, true, "CREATED".to_owned())
        };

        if session.lifecycle_state == SessionLifecycleState::Interrupted {
            return Err(anyhow!("session interrupted"));
        }

        let skill_resolution = executor
            .resolve_gateway_skill_attachments(&session.workspace_id, &skill_names)
            .await?;
        let applied_skills = skill_resolution
            .attached
            .iter()
            .filter(|attachment| attachment.source != "lifecycle")
            .map(|attachment| attachment.skill_name.clone())
            .collect();

        let result = executor
            .execute_gateway_prepared_submit(PreparedSubmitForSessionInput {
                session,
                prompt_text,
                skill_resolution,
                gateway_ingress: Some(GatewayIngressContext {
                    gateway_name,
                    external_thread_id,
                    binding_state,
                }),
                channel_evidence: None,
                prompt_mode: PromptExecutionMode::Normal,
            })
            .await?;

        Ok(GatewaySubmitPromptResult {
            session_id: result.session_id,
            task_id: result.task_id,
            task_lifecycle_state: result.task_lifecycle_state,
            created_session,
            applied_skills,
        })
    }

    pub(crate) async fn execute_channel_ingress_prompt_submit<E>(
        &self,
        executor: &E,
        prepared: ChannelIngressPromptSubmit,
    ) -> Result<ChannelIngressResult>
    where
        E: ChannelIngressPromptSubmitExecutionPort + ?Sized,
    {
        let skill_resolution = executor
            .resolve_channel_ingress_skill_attachments(
                &prepared.session.workspace_id,
                &prepared.skill_names,
            )
            .await?;
        let result = executor
            .execute_channel_ingress_prepared_submit(PreparedSubmitForSessionInput {
                session: prepared.session,
                prompt_text: prepared.prompt_text,
                skill_resolution,
                gateway_ingress: Some(prepared.gateway_ingress),
                channel_evidence: Some(prepared.channel_evidence),
                prompt_mode: PromptExecutionMode::Normal,
            })
            .await?;
        executor
            .fire_channel_ingress_watch_triggers(
                &prepared.trigger_adapter_id,
                &prepared.trigger_external_thread_id,
                &prepared.trigger_external_message_id,
                OffsetDateTime::now_utc(),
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

    pub(crate) async fn ensure_builtin_channel_seeds(&self) -> Result<Vec<ChannelSnapshot>> {
        let now = OffsetDateTime::now_utc();
        if self
            .deps
            .channels
            .get_channel_by_adapter_id("feishu.default")
            .await?
            .is_none()
        {
            self.deps
                .channels
                .upsert_channel(Channel::new(
                    ChannelId(Uuid::new_v4()),
                    ChannelKind::Feishu,
                    "feishu.default",
                    ChannelRiskClass::TeamCollaboration,
                    vec![
                        ChannelCapability::InboundText,
                        ChannelCapability::OutboundText,
                    ],
                    now,
                ))
                .await?;
        }
        if self
            .deps
            .channels
            .get_channel_by_adapter_id("email.default")
            .await?
            .is_none()
        {
            self.deps
                .channels
                .upsert_channel(Channel::new(
                    ChannelId(Uuid::new_v4()),
                    ChannelKind::Email,
                    "email.default",
                    ChannelRiskClass::AsyncPersonal,
                    vec![
                        ChannelCapability::InboundText,
                        ChannelCapability::OutboundText,
                    ],
                    now,
                ))
                .await?;
        }
        self.list_channels().await
    }

    pub(crate) async fn list_channels(&self) -> Result<Vec<ChannelSnapshot>> {
        Ok(self
            .deps
            .channels
            .list_channels()
            .await?
            .into_iter()
            .map(build_channel_snapshot)
            .collect())
    }

    pub(crate) async fn enable_channel_by_adapter_id(
        &self,
        adapter_id: &str,
    ) -> Result<ChannelSnapshot> {
        self.set_channel_enabled_by_adapter_id(adapter_id, true)
            .await
    }

    pub(crate) async fn disable_channel_by_adapter_id(
        &self,
        adapter_id: &str,
    ) -> Result<ChannelSnapshot> {
        self.set_channel_enabled_by_adapter_id(adapter_id, false)
            .await
    }

    async fn set_channel_enabled_by_adapter_id(
        &self,
        adapter_id: &str,
        enabled: bool,
    ) -> Result<ChannelSnapshot> {
        let Some(channel) = self
            .deps
            .channels
            .get_channel_by_adapter_id(adapter_id)
            .await?
        else {
            return Err(anyhow!("channel not found: {adapter_id}"));
        };
        let Some(channel) = self
            .deps
            .channels
            .set_channel_enabled(&channel.channel_id, enabled)
            .await?
        else {
            return Err(anyhow!("channel not found: {adapter_id}"));
        };
        Ok(build_channel_snapshot(channel))
    }

    pub(crate) async fn test_channel_transport(
        &self,
        adapter_id: &str,
    ) -> Result<ChannelTransportTestSnapshot> {
        self.ensure_builtin_channel_seeds().await?;
        let Some(channel) = self
            .deps
            .channels
            .get_channel_by_adapter_id(adapter_id)
            .await?
        else {
            return Err(anyhow!("channel not found: {adapter_id}"));
        };
        let transport = build_channel_transport(&channel.adapter_id, &channel.kind)?;
        let result = transport.test_transport().await?;
        Ok(ChannelTransportTestSnapshot {
            adapter_id: result.adapter_id,
            status: result.status,
            details: result.details,
            checked_at: result.checked_at,
        })
    }

    pub(crate) async fn submit_channel_ingress(
        &self,
        request: ChannelIngressRequest,
    ) -> Result<ChannelIngressWorkflowStep> {
        let Some(channel) = self
            .deps
            .channels
            .get_channel_by_adapter_id(&request.adapter_id)
            .await?
        else {
            return Err(anyhow!("channel not found: {}", request.adapter_id));
        };
        if channel.state != ChannelState::Enabled {
            return Err(anyhow!("channel disabled: {}", request.adapter_id));
        }

        let now = OffsetDateTime::now_utc();
        let cursor = request.cursor.clone().unwrap_or_default();
        let received_at = parse_optional_rfc3339(request.received_at.as_deref()).unwrap_or(now);
        let payload_hash = compute_channel_payload_hash(
            &request.adapter_id,
            &request.external_message_id,
            &request.external_thread_id,
            &request.external_user_id,
            &request.text,
            &request.attachments_json,
        );
        let attachment_skipped_reason = detect_attachment_skipped_reason(&request.attachments_json);

        let identity_binding = self
            .deps
            .channels
            .get_identity_binding(&channel.channel_id, &request.external_user_id)
            .await?;
        let thread_binding = self
            .deps
            .channels
            .get_thread_binding(&channel.channel_id, &request.external_thread_id)
            .await?;

        if self
            .deps
            .channels
            .get_latest_ingress_diagnostic(&channel.channel_id, &request.external_message_id)
            .await?
            .is_some()
        {
            let _ = self
                .deps
                .channels
                .record_ingress_diagnostic(
                    ChannelIngressDiagnostic::new(
                        ChannelIngressDiagnosticId(Uuid::new_v4()),
                        channel.channel_id.clone(),
                        request.external_message_id.clone(),
                        request.external_thread_id.clone(),
                        request.external_user_id.clone(),
                        cursor,
                        payload_hash,
                        received_at,
                        now,
                    )
                    .with_duplicate_reason("external_message_id already recorded"),
                )
                .await?;
            let (session_id, task_id, task_state) = if let Some(thread) = thread_binding.as_ref() {
                if let Some(task) = self
                    .deps
                    .tasks
                    .latest_channel_task_for_session(&thread.session_id)
                    .await?
                {
                    (
                        thread.session_id.0.to_string(),
                        task.task_id.0.to_string(),
                        task.lifecycle_state.as_str().to_owned(),
                    )
                } else {
                    (String::new(), String::new(), String::new())
                }
            } else {
                (String::new(), String::new(), String::new())
            };
            return Ok(ChannelIngressWorkflowStep::Complete(ChannelIngressResult {
                session_id,
                task_id,
                task_lifecycle_state: task_state,
                created_session: false,
                duplicate_ingress: true,
                binding_state: derive_binding_state(
                    identity_binding.as_ref(),
                    thread_binding.as_ref(),
                ),
                binding_decision_id: None,
                ingress_diagnostic_id: None,
                duplicate_reason: Some("external_message_id already recorded".to_owned()),
            }));
        }

        let mut binding_decision_id = None;

        if matches!(
            identity_binding.as_ref().map(|binding| &binding.state),
            Some(ChannelIdentityBindingState::Rejected)
        ) || matches!(
            thread_binding.as_ref().map(|binding| &binding.state),
            Some(ChannelThreadBindingState::Rejected)
        ) {
            let decision = ChannelBindingDecision {
                binding_decision_id: ChannelBindingDecisionId(Uuid::new_v4()),
                channel_id: channel.channel_id.clone(),
                external_user_id: request.external_user_id.clone(),
                external_thread_id: request.external_thread_id.clone(),
                identity_binding_id: identity_binding
                    .as_ref()
                    .map(|binding| binding.identity_binding_id.clone()),
                thread_binding_id: thread_binding
                    .as_ref()
                    .map(|binding| binding.thread_binding_id.clone()),
                decision_kind: ChannelBindingDecisionKind::Rejected,
                reason: "binding previously rejected".to_owned(),
                operator_id: "system".to_owned(),
                created_at: now,
            };
            self.deps
                .channels
                .record_binding_decision(decision.clone())
                .await?;
            binding_decision_id = Some(decision.binding_decision_id.0.to_string());
            let diagnostic = self
                .deps
                .channels
                .record_ingress_diagnostic(
                    ChannelIngressDiagnostic::new(
                        ChannelIngressDiagnosticId(Uuid::new_v4()),
                        channel.channel_id.clone(),
                        request.external_message_id,
                        request.external_thread_id,
                        request.external_user_id,
                        cursor,
                        payload_hash,
                        received_at,
                        now,
                    )
                    .with_binding_decision_id(decision.binding_decision_id),
                )
                .await?;
            return Ok(ChannelIngressWorkflowStep::Complete(ChannelIngressResult {
                session_id: String::new(),
                task_id: String::new(),
                task_lifecycle_state: String::new(),
                created_session: false,
                duplicate_ingress: false,
                binding_state: "REJECTED".to_owned(),
                binding_decision_id,
                ingress_diagnostic_id: Some(diagnostic.ingress_diagnostic_id.0.to_string()),
                duplicate_reason: None,
            }));
        }

        let identity_binding = if let Some(binding) = identity_binding {
            binding
        } else {
            let mut binding = ChannelIdentityBinding::new(
                Uuid::new_v4(),
                channel.channel_id.clone(),
                request.external_user_id.clone(),
                "default",
                now,
            );
            binding.state = ChannelIdentityBindingState::ReviewNeeded;
            self.deps.channels.upsert_identity_binding(binding).await?
        };

        let active_identity = identity_binding.state == ChannelIdentityBindingState::Active;
        let active_thread = matches!(
            thread_binding.as_ref().map(|binding| &binding.state),
            Some(ChannelThreadBindingState::Active)
        );
        if !(active_identity && active_thread) {
            let decision = ChannelBindingDecision {
                binding_decision_id: ChannelBindingDecisionId(Uuid::new_v4()),
                channel_id: channel.channel_id.clone(),
                external_user_id: request.external_user_id.clone(),
                external_thread_id: request.external_thread_id.clone(),
                identity_binding_id: Some(identity_binding.identity_binding_id.clone()),
                thread_binding_id: thread_binding
                    .as_ref()
                    .map(|binding| binding.thread_binding_id.clone()),
                decision_kind: ChannelBindingDecisionKind::Observed,
                reason: "binding review required before runtime task creation".to_owned(),
                operator_id: "system".to_owned(),
                created_at: now,
            };
            self.deps
                .channels
                .record_binding_decision(decision.clone())
                .await?;
            let mut diagnostic = ChannelIngressDiagnostic::new(
                ChannelIngressDiagnosticId(Uuid::new_v4()),
                channel.channel_id.clone(),
                request.external_message_id,
                request.external_thread_id,
                request.external_user_id,
                cursor,
                payload_hash,
                received_at,
                now,
            )
            .with_binding_decision_id(decision.binding_decision_id.clone());
            if let Some(reason) = attachment_skipped_reason {
                diagnostic = diagnostic.with_attachment_skipped_reason(reason);
            }
            let diagnostic = self
                .deps
                .channels
                .record_ingress_diagnostic(diagnostic)
                .await?;
            return Ok(ChannelIngressWorkflowStep::Complete(ChannelIngressResult {
                session_id: String::new(),
                task_id: String::new(),
                task_lifecycle_state: String::new(),
                created_session: false,
                duplicate_ingress: false,
                binding_state: "REVIEW_NEEDED".to_owned(),
                binding_decision_id: Some(decision.binding_decision_id.0.to_string()),
                ingress_diagnostic_id: Some(diagnostic.ingress_diagnostic_id.0.to_string()),
                duplicate_reason: None,
            }));
        }

        let Some(thread) = thread_binding else {
            return Err(anyhow!("active channel thread binding missing"));
        };
        let Some(session) = self
            .deps
            .sessions
            .get_channel_session(&thread.session_id)
            .await?
        else {
            return Err(anyhow!("channel thread binding session not found"));
        };

        if session.lifecycle_state == SessionLifecycleState::Interrupted {
            return Err(anyhow!("session interrupted"));
        }

        let adapter_id = request.adapter_id.clone();
        let external_message_id = request.external_message_id.clone();
        let external_thread_id = request.external_thread_id.clone();
        let external_user_id = request.external_user_id.clone();
        let prompt_text = request.text.clone();
        let attachments_json = request.attachments_json.clone();
        let skill_names = request.skill_names.clone();

        let mut event = IngressEvent::received_text(
            Uuid::new_v4(),
            channel.channel_id.clone(),
            external_message_id.clone(),
            external_thread_id.clone(),
            external_user_id.clone(),
            prompt_text.clone(),
            now,
        );
        event.attachments_json = attachments_json;
        let recorded_ingress_event = self.deps.channels.record_ingress_event(event).await?;

        let mut diagnostic = ChannelIngressDiagnostic::new(
            ChannelIngressDiagnosticId(Uuid::new_v4()),
            channel.channel_id.clone(),
            external_message_id.clone(),
            external_thread_id.clone(),
            external_user_id.clone(),
            cursor,
            payload_hash,
            received_at,
            now,
        );
        if let Some(reason) = attachment_skipped_reason.as_ref() {
            diagnostic = diagnostic.with_attachment_skipped_reason(reason.clone());
        }
        let diagnostic = self
            .deps
            .channels
            .record_ingress_diagnostic(diagnostic)
            .await?;
        let ingress_diagnostic_id = diagnostic.ingress_diagnostic_id.0.to_string();
        Ok(ChannelIngressWorkflowStep::SubmitPrompt(
            ChannelIngressPromptSubmit {
                session,
                prompt_text,
                skill_names,
                gateway_ingress: GatewayIngressContext {
                    gateway_name: adapter_id.clone(),
                    external_thread_id: external_thread_id.clone(),
                    binding_state: "ACTIVE".to_owned(),
                },
                channel_evidence: ChannelPromptEvidenceInput {
                    adapter_id: adapter_id.clone(),
                    channel_kind: channel.kind.as_str().to_owned(),
                    risk_class: channel.risk_class.as_str().to_owned(),
                    external_message_id: external_message_id.clone(),
                    external_thread_id: external_thread_id.clone(),
                    external_user_id,
                    identity_binding_id: Some(identity_binding.identity_binding_id.0.to_string()),
                    thread_binding_id: Some(thread.thread_binding_id.0.to_string()),
                    binding_state: "ACTIVE".to_owned(),
                    attachment_skipped_reason,
                    ingress_diagnostic_id: Some(ingress_diagnostic_id.clone()),
                    source_ingress_event_id: Some(
                        recorded_ingress_event.ingress_event_id.0.to_string(),
                    ),
                },
                trigger_adapter_id: adapter_id,
                trigger_external_thread_id: external_thread_id,
                trigger_external_message_id: external_message_id,
                binding_decision_id,
                ingress_diagnostic_id,
            },
        ))
    }

    pub(crate) async fn poll_channel_transport(
        &self,
        adapter_id: &str,
        cursor: Option<String>,
        limit: usize,
    ) -> Result<ChannelTransportPollWorkflow> {
        self.ensure_builtin_channel_seeds().await?;
        let Some(channel) = self
            .deps
            .channels
            .get_channel_by_adapter_id(adapter_id)
            .await?
        else {
            return Err(anyhow!("channel not found: {adapter_id}"));
        };
        if channel.state != ChannelState::Enabled {
            return Err(anyhow!("channel disabled: {adapter_id}"));
        }

        let transport = build_channel_transport(&channel.adapter_id, &channel.kind)?;
        let batch = transport.poll_inbound(cursor.clone()).await?;
        let mut accepted_messages = 0;
        let mut review_needed = 0;
        let mut duplicate_messages = 0;
        let mut prompt_submits = Vec::new();
        let poll_received_at = format_rfc3339(OffsetDateTime::now_utc())?;

        for message in batch.messages.iter().take(limit) {
            let step = self
                .submit_channel_ingress(ChannelIngressRequest {
                    adapter_id: channel.adapter_id.clone(),
                    external_message_id: message.external_message_id.clone(),
                    external_thread_id: message.external_thread_id.clone(),
                    external_user_id: message.external_user_id.clone(),
                    text: message.text.clone(),
                    attachments_json: message.attachments_json.clone(),
                    cursor: batch.next_cursor.clone(),
                    received_at: Some(poll_received_at.clone()),
                    skill_names: vec![],
                })
                .await?;
            match step {
                ChannelIngressWorkflowStep::Complete(result) => {
                    if result.duplicate_ingress {
                        duplicate_messages += 1;
                    }
                    match result.binding_state.as_str() {
                        "ACTIVE" => accepted_messages += 1,
                        "REVIEW_NEEDED" => review_needed += 1,
                        _ => {}
                    }
                }
                ChannelIngressWorkflowStep::SubmitPrompt(prepared) => {
                    accepted_messages += 1;
                    prompt_submits.push(prepared);
                }
            }
        }

        Ok(ChannelTransportPollWorkflow {
            snapshot: ChannelTransportPollSnapshot {
                adapter_id: batch.adapter_id,
                cursor: batch.cursor,
                next_cursor: batch.next_cursor,
                polled_messages: batch.messages.into_iter().take(limit).count(),
                accepted_messages,
                review_needed,
                duplicate_messages,
                degraded_reason: batch.degraded_reason,
            },
            prompt_submits,
        })
    }

    pub(crate) async fn submit_feishu_callback_ingress<V>(
        &self,
        request: FeishuCallbackIngressRequest,
        verifier: &V,
    ) -> Result<FeishuCallbackIngressWorkflowStep>
    where
        V: FeishuCallbackVerifierPort + ?Sized,
    {
        match feishu_callback_workflow::prepare_callback_ingress(
            self.deps.channels.as_ref(),
            request,
            verifier,
        )
        .await?
        {
            feishu_callback_workflow::FeishuCallbackWorkflowStep::Complete(result) => {
                Ok(FeishuCallbackIngressWorkflowStep::Complete(result))
            }
            feishu_callback_workflow::FeishuCallbackWorkflowStep::SubmitIngress(request) => {
                match self.submit_channel_ingress(request).await? {
                    ChannelIngressWorkflowStep::Complete(ingress) => {
                        Ok(FeishuCallbackIngressWorkflowStep::Complete(
                            feishu_callback_workflow::accepted_from_ingress(ingress),
                        ))
                    }
                    ChannelIngressWorkflowStep::SubmitPrompt(prepared) => {
                        Ok(FeishuCallbackIngressWorkflowStep::SubmitPrompt(prepared))
                    }
                }
            }
        }
    }

    pub(crate) async fn upsert_feishu_channel_config(
        &self,
        config: FeishuChannelConfig,
    ) -> Result<FeishuChannelConfig> {
        self.deps
            .channels
            .upsert_feishu_channel_config(config)
            .await
    }

    pub(crate) async fn run_feishu_transport_check<F>(
        &self,
        request: FeishuTransportCheckRequest,
        transport: &F,
    ) -> Result<FeishuTransportCheckSnapshot>
    where
        F: FeishuOutboundTransportPort + ?Sized,
    {
        feishu_transport_check_workflow::run_feishu_transport_check(
            self.deps.channels.as_ref(),
            request,
            transport,
        )
        .await
    }

    pub(crate) async fn list_channel_identity_bindings(
        &self,
        adapter_id: Option<&str>,
    ) -> Result<Vec<ChannelIdentityBindingSnapshot>> {
        let channels = match adapter_id {
            Some(value) => self
                .deps
                .channels
                .get_channel_by_adapter_id(value)
                .await?
                .into_iter()
                .collect::<Vec<_>>(),
            None => self.deps.channels.list_channels().await?,
        };
        let mut snapshots = Vec::new();
        for channel in channels {
            let diagnostics = self
                .deps
                .channels
                .list_binding_decisions(Some(&channel.channel_id), 256)
                .await?;
            let mut seen = std::collections::BTreeSet::new();
            for decision in diagnostics {
                if !seen.insert(decision.external_user_id.clone()) {
                    continue;
                }
                if let Some(binding) = self
                    .deps
                    .channels
                    .get_identity_binding(&channel.channel_id, &decision.external_user_id)
                    .await?
                {
                    snapshots.push(ChannelIdentityBindingSnapshot {
                        identity_binding_id: binding.identity_binding_id.0.to_string(),
                        adapter_id: channel.adapter_id.clone(),
                        external_user_id: binding.external_user_id,
                        workspace_id: binding.workspace_id,
                        state: binding.state.as_str().to_owned(),
                    });
                }
            }
        }
        Ok(snapshots)
    }

    pub(crate) async fn reject_channel_binding(
        &self,
        request: ChannelBindingReviewRequest,
    ) -> Result<ChannelBindingDecisionSnapshot> {
        let Some(channel) = self
            .deps
            .channels
            .get_channel_by_adapter_id(&request.adapter_id)
            .await?
        else {
            return Err(anyhow!("channel not found: {}", request.adapter_id));
        };
        let now = OffsetDateTime::now_utc();
        let identity = match self
            .deps
            .channels
            .get_identity_binding(&channel.channel_id, &request.external_user_id)
            .await?
        {
            Some(mut binding) => {
                binding.state = ChannelIdentityBindingState::Rejected;
                self.deps.channels.upsert_identity_binding(binding).await?
            }
            None => {
                let mut binding = ChannelIdentityBinding::new(
                    Uuid::new_v4(),
                    channel.channel_id.clone(),
                    request.external_user_id.clone(),
                    request.workspace_id.clone(),
                    now,
                );
                binding.state = ChannelIdentityBindingState::Rejected;
                self.deps.channels.upsert_identity_binding(binding).await?
            }
        };
        if let Some(mut binding) = self
            .deps
            .channels
            .get_thread_binding(&channel.channel_id, &request.external_thread_id)
            .await?
        {
            binding.state = ChannelThreadBindingState::Rejected;
            self.deps.channels.upsert_thread_binding(binding).await?;
        }
        let decision = self
            .deps
            .channels
            .record_binding_decision(ChannelBindingDecision {
                binding_decision_id: ChannelBindingDecisionId(Uuid::new_v4()),
                channel_id: channel.channel_id,
                external_user_id: request.external_user_id,
                external_thread_id: request.external_thread_id,
                identity_binding_id: Some(identity.identity_binding_id),
                thread_binding_id: None,
                decision_kind: ChannelBindingDecisionKind::Rejected,
                reason: request.reason,
                operator_id: request.operator_id,
                created_at: now,
            })
            .await?;
        build_channel_binding_decision_snapshot(decision, channel.adapter_id)
    }

    pub(crate) async fn approve_channel_binding(
        &self,
        request: ChannelBindingReviewRequest,
    ) -> Result<ChannelBindingDecisionSnapshot> {
        let Some(channel) = self
            .deps
            .channels
            .get_channel_by_adapter_id(&request.adapter_id)
            .await?
        else {
            return Err(anyhow!("channel not found: {}", request.adapter_id));
        };
        let now = OffsetDateTime::now_utc();
        let identity = match self
            .deps
            .channels
            .get_identity_binding(&channel.channel_id, &request.external_user_id)
            .await?
        {
            Some(mut binding) => {
                binding.state = ChannelIdentityBindingState::Active;
                binding.workspace_id = request.workspace_id.clone();
                self.deps.channels.upsert_identity_binding(binding).await?
            }
            None => {
                self.deps
                    .channels
                    .upsert_identity_binding(ChannelIdentityBinding::new(
                        Uuid::new_v4(),
                        channel.channel_id.clone(),
                        request.external_user_id.clone(),
                        request.workspace_id.clone(),
                        now,
                    ))
                    .await?
            }
        };
        let session = if let Some(session_id) = request.session_id.as_deref() {
            let session_id = SessionId(Uuid::parse_str(session_id)?);
            self.deps
                .sessions
                .get_channel_session(&session_id)
                .await?
                .ok_or_else(|| anyhow!("session not found"))?
        } else {
            self.deps.sessions.create_channel_session().await?
        };
        let thread = match self
            .deps
            .channels
            .get_thread_binding(&channel.channel_id, &request.external_thread_id)
            .await?
        {
            Some(mut binding) => {
                binding.session_id = session.session_id.clone();
                binding.workspace_id = request.workspace_id.clone();
                binding.state = ChannelThreadBindingState::Active;
                self.deps.channels.upsert_thread_binding(binding).await?
            }
            None => {
                self.deps
                    .channels
                    .upsert_thread_binding(ChannelThreadBinding::new(
                        Uuid::new_v4(),
                        channel.channel_id.clone(),
                        request.external_thread_id.clone(),
                        session.session_id.clone(),
                        request.workspace_id.clone(),
                        now,
                    ))
                    .await?
            }
        };
        let decision = self
            .deps
            .channels
            .record_binding_decision(ChannelBindingDecision::approved(
                ChannelBindingDecisionId(Uuid::new_v4()),
                channel.channel_id,
                request.external_user_id,
                request.external_thread_id,
                Some(identity.identity_binding_id),
                Some(thread.thread_binding_id),
                request.reason,
                request.operator_id,
                now,
            ))
            .await?;
        build_channel_binding_decision_snapshot(decision, channel.adapter_id)
    }

    pub(crate) async fn reset_channel_identity_binding(
        &self,
        binding_id: &str,
        reason: String,
        operator_id: String,
    ) -> Result<Option<ChannelIdentityBindingSnapshot>> {
        let binding_id = ChannelIdentityBindingId(Uuid::parse_str(binding_id)?);
        let Some(binding) = self
            .deps
            .channels
            .update_identity_binding_state(&binding_id, ChannelIdentityBindingState::Reset)
            .await?
        else {
            return Ok(None);
        };
        let Some(channel) = self.deps.channels.get_channel(&binding.channel_id).await? else {
            return Ok(None);
        };
        self.deps
            .channels
            .record_binding_decision(ChannelBindingDecision {
                binding_decision_id: ChannelBindingDecisionId(Uuid::new_v4()),
                channel_id: binding.channel_id.clone(),
                external_user_id: binding.external_user_id.clone(),
                external_thread_id: "*".to_owned(),
                identity_binding_id: Some(binding.identity_binding_id.clone()),
                thread_binding_id: None,
                decision_kind: ChannelBindingDecisionKind::Reset,
                reason,
                operator_id,
                created_at: OffsetDateTime::now_utc(),
            })
            .await?;
        Ok(Some(ChannelIdentityBindingSnapshot {
            identity_binding_id: binding.identity_binding_id.0.to_string(),
            adapter_id: channel.adapter_id,
            external_user_id: binding.external_user_id,
            workspace_id: binding.workspace_id,
            state: binding.state.as_str().to_owned(),
        }))
    }

    pub(crate) async fn reset_channel_thread_binding(
        &self,
        binding_id: &str,
        reason: String,
        operator_id: String,
    ) -> Result<Option<ChannelThreadBindingSnapshot>> {
        let binding_id = ChannelThreadBindingId(Uuid::parse_str(binding_id)?);
        let Some(binding) = self
            .deps
            .channels
            .update_thread_binding_state(&binding_id, ChannelThreadBindingState::Reset)
            .await?
        else {
            return Ok(None);
        };
        let Some(channel) = self.deps.channels.get_channel(&binding.channel_id).await? else {
            return Ok(None);
        };
        self.deps
            .channels
            .record_binding_decision(ChannelBindingDecision {
                binding_decision_id: ChannelBindingDecisionId(Uuid::new_v4()),
                channel_id: binding.channel_id.clone(),
                external_user_id: "*".to_owned(),
                external_thread_id: binding.external_thread_id.clone(),
                identity_binding_id: None,
                thread_binding_id: Some(binding.thread_binding_id.clone()),
                decision_kind: ChannelBindingDecisionKind::Reset,
                reason,
                operator_id,
                created_at: OffsetDateTime::now_utc(),
            })
            .await?;
        Ok(Some(build_channel_thread_binding_snapshot(
            binding,
            channel.adapter_id,
        )))
    }

    pub(crate) async fn rebind_channel_thread(
        &self,
        binding_id: &str,
        session_id: &str,
        workspace_id: String,
        reason: String,
        operator_id: String,
    ) -> Result<Option<ChannelThreadBindingSnapshot>> {
        let binding_id = ChannelThreadBindingId(Uuid::parse_str(binding_id)?);
        let session_id = SessionId(Uuid::parse_str(session_id)?);
        let Some(binding) = self
            .deps
            .channels
            .rebind_thread(&binding_id, session_id, workspace_id)
            .await?
        else {
            return Ok(None);
        };
        let Some(channel) = self.deps.channels.get_channel(&binding.channel_id).await? else {
            return Ok(None);
        };
        self.deps
            .channels
            .record_binding_decision(ChannelBindingDecision {
                binding_decision_id: ChannelBindingDecisionId(Uuid::new_v4()),
                channel_id: binding.channel_id.clone(),
                external_user_id: "*".to_owned(),
                external_thread_id: binding.external_thread_id.clone(),
                identity_binding_id: None,
                thread_binding_id: Some(binding.thread_binding_id.clone()),
                decision_kind: ChannelBindingDecisionKind::Rebound,
                reason,
                operator_id,
                created_at: OffsetDateTime::now_utc(),
            })
            .await?;
        Ok(Some(build_channel_thread_binding_snapshot(
            binding,
            channel.adapter_id,
        )))
    }

    pub(crate) async fn list_channel_thread_bindings(
        &self,
        adapter_id: Option<&str>,
    ) -> Result<Vec<ChannelThreadBindingSnapshot>> {
        let channel = match adapter_id {
            Some(adapter_id) => {
                self.deps
                    .channels
                    .get_channel_by_adapter_id(adapter_id)
                    .await?
            }
            None => None,
        };
        let bindings = self
            .deps
            .channels
            .list_thread_bindings(channel.as_ref().map(|channel| &channel.channel_id))
            .await?;
        let mut snapshots = Vec::with_capacity(bindings.len());
        for binding in bindings {
            let Some(channel) = self.deps.channels.get_channel(&binding.channel_id).await? else {
                continue;
            };
            snapshots.push(build_channel_thread_binding_snapshot(
                binding,
                channel.adapter_id,
            ));
        }
        Ok(snapshots)
    }

    pub(crate) async fn list_channel_binding_decisions(
        &self,
        adapter_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<ChannelBindingDecisionSnapshot>> {
        let channel = match adapter_id {
            Some(adapter_id) => {
                self.deps
                    .channels
                    .get_channel_by_adapter_id(adapter_id)
                    .await?
            }
            None => None,
        };
        let decisions = self
            .deps
            .channels
            .list_binding_decisions(channel.as_ref().map(|value| &value.channel_id), limit)
            .await?;
        let mut snapshots = Vec::with_capacity(decisions.len());
        for decision in decisions {
            let Some(channel) = self.deps.channels.get_channel(&decision.channel_id).await? else {
                continue;
            };
            snapshots.push(build_channel_binding_decision_snapshot(
                decision,
                channel.adapter_id,
            )?);
        }
        Ok(snapshots)
    }

    pub(crate) async fn list_channel_ingress_diagnostics(
        &self,
        adapter_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<ChannelIngressDiagnosticSnapshot>> {
        let channel = match adapter_id {
            Some(adapter_id) => {
                self.deps
                    .channels
                    .get_channel_by_adapter_id(adapter_id)
                    .await?
            }
            None => None,
        };
        let diagnostics = self
            .deps
            .channels
            .list_ingress_diagnostics(channel.as_ref().map(|value| &value.channel_id), limit)
            .await?;
        let mut snapshots = Vec::with_capacity(diagnostics.len());
        for diagnostic in diagnostics {
            let Some(channel) = self
                .deps
                .channels
                .get_channel(&diagnostic.channel_id)
                .await?
            else {
                continue;
            };
            let identity_binding = self
                .deps
                .channels
                .get_identity_binding(&diagnostic.channel_id, &diagnostic.external_user_id)
                .await?;
            let thread_binding = self
                .deps
                .channels
                .get_thread_binding(&diagnostic.channel_id, &diagnostic.external_thread_id)
                .await?;
            snapshots.push(build_channel_ingress_diagnostic_snapshot(
                diagnostic,
                channel.adapter_id,
                derive_binding_state(identity_binding.as_ref(), thread_binding.as_ref()),
            )?);
        }
        Ok(snapshots)
    }

    pub(crate) async fn queue_channel_assistant_response(
        &self,
        session_id: &str,
        body_text: String,
    ) -> Result<QueuedChannelDeliverySnapshot> {
        let session_id = zen_agent_domain::SessionId(Uuid::parse_str(session_id)?);
        let Some(thread) = self
            .deps
            .channels
            .list_thread_bindings(None)
            .await?
            .into_iter()
            .find(|binding| binding.session_id == session_id)
        else {
            return Err(anyhow!("channel thread binding not found for session"));
        };

        self.queue_channel_assistant_response_for_binding(thread, body_text)
            .await
    }

    pub(crate) async fn queue_channel_assistant_response_for_thread(
        &self,
        thread_binding_id: &str,
        body_text: String,
    ) -> Result<QueuedChannelDeliverySnapshot> {
        let thread_binding_id = ChannelThreadBindingId(Uuid::parse_str(thread_binding_id)?);
        let Some(thread) = self
            .deps
            .channels
            .list_thread_bindings(None)
            .await?
            .into_iter()
            .find(|binding| binding.thread_binding_id == thread_binding_id)
        else {
            return Err(anyhow!("channel thread binding not found"));
        };

        self.queue_channel_assistant_response_for_binding(thread, body_text)
            .await
    }

    pub(crate) async fn queue_channel_task_completion_delivery(
        &self,
        task_id: TaskId,
        evidence: ChannelPromptEvidenceRecordedPayload,
        assistant_text: String,
    ) -> Result<Option<QueuedChannelDeliverySnapshot>> {
        if assistant_text.trim().is_empty() {
            return Ok(None);
        }
        let Some(thread_binding_id) = evidence.thread_binding_id.as_deref() else {
            return Ok(None);
        };
        let purpose = CHANNEL_DELIVERY_PURPOSE_TASK_COMPLETION_REPLY;
        if let Some(existing) = self
            .deps
            .channels
            .get_task_delivery_link(&task_id, purpose)
            .await?
        {
            return Ok(Some(QueuedChannelDeliverySnapshot {
                egress_event_id: existing.egress_event_id.0.to_string(),
                delivery_attempt_id: existing.delivery_attempt_id.0.to_string(),
                delivery_state: "LINKED".to_owned(),
            }));
        }

        let task_id_summary = format!("task:***{}", &task_id.0.to_string()[28..]);
        let source = ChannelDeliverySource::task_completion_reply(task_id_summary);
        source.validate()?;
        let queued = self
            .queue_channel_assistant_response_for_thread(thread_binding_id, assistant_text)
            .await?;
        self.deps
            .channels
            .record_task_delivery_link(ChannelTaskDeliveryLink {
                task_delivery_link_id: ChannelTaskDeliveryLinkId(Uuid::new_v4()),
                task_id,
                delivery_purpose: source.delivery_purpose().to_owned(),
                egress_event_id: EgressEventId(Uuid::parse_str(&queued.egress_event_id)?),
                delivery_attempt_id: DeliveryAttemptId(Uuid::parse_str(
                    &queued.delivery_attempt_id,
                )?),
                created_at: OffsetDateTime::now_utc(),
            })
            .await?;
        Ok(Some(queued))
    }

    async fn queue_channel_assistant_response_for_binding(
        &self,
        thread: ChannelThreadBinding,
        body_text: String,
    ) -> Result<QueuedChannelDeliverySnapshot> {
        let now = OffsetDateTime::now_utc();
        let egress = self
            .deps
            .channels
            .record_egress_event(EgressEvent::assistant_response(
                Uuid::new_v4(),
                thread.channel_id,
                thread.thread_binding_id,
                body_text,
                now,
            ))
            .await?;
        let attempt = self
            .deps
            .channels
            .enqueue_delivery_attempt(DeliveryAttempt::queued(
                Uuid::new_v4(),
                egress.egress_event_id.clone(),
                now,
            ))
            .await?;
        Ok(QueuedChannelDeliverySnapshot {
            egress_event_id: egress.egress_event_id.0.to_string(),
            delivery_attempt_id: attempt.delivery_attempt_id.0.to_string(),
            delivery_state: attempt.state.as_str().to_owned(),
        })
    }

    pub(crate) async fn list_channel_delivery_attempts(
        &self,
        limit: usize,
    ) -> Result<Vec<ChannelDeliveryAttemptSnapshot>> {
        let mut snapshots = Vec::new();
        for attempt in self.deps.channels.list_delivery_attempts(limit).await? {
            let egress = self
                .deps
                .channels
                .get_egress_event(&attempt.egress_event_id)
                .await?;
            snapshots.push(ChannelDeliveryAttemptSnapshot {
                delivery_attempt_id: attempt.delivery_attempt_id.0.to_string(),
                egress_event_id: attempt.egress_event_id.0.to_string(),
                thread_binding_id: egress
                    .as_ref()
                    .map(|event| event.thread_binding_id.0.to_string())
                    .unwrap_or_default(),
                state: attempt.state.as_str().to_owned(),
                details: attempt.details,
                retry_count: attempt.retry_count,
                max_attempts: attempt.max_attempts,
                next_attempt_at: format_optional_timestamp(attempt.next_attempt_at),
                last_error: attempt.last_error.unwrap_or_default(),
                terminal_reason: attempt.terminal_reason.unwrap_or_default(),
                adapter_payload_hash: attempt.adapter_payload_hash.unwrap_or_default(),
            });
        }
        Ok(snapshots)
    }

    pub(crate) async fn tick_channel_delivery(
        &self,
        limit: usize,
    ) -> Result<ChannelDeliveryTickResult> {
        let now = OffsetDateTime::now_utc();
        let attempts = self
            .deps
            .channels
            .list_due_delivery_attempts(now, limit)
            .await?;
        let mut result = ChannelDeliveryTickResult {
            processed_attempts: 0,
            sent: 0,
            retry_scheduled: 0,
            degraded: 0,
            failed: 0,
        };

        for attempt in attempts {
            result.processed_attempts += 1;
            let in_progress = self
                .deps
                .channels
                .update_delivery_attempt(attempt.clone().in_progress(now))
                .await?;
            let Some(egress) = self
                .deps
                .channels
                .get_egress_event(&in_progress.egress_event_id)
                .await?
            else {
                let _ = self
                    .deps
                    .channels
                    .update_delivery_attempt(in_progress.failed("egress event missing", now))
                    .await?;
                result.failed += 1;
                continue;
            };
            let Some(channel) = self.deps.channels.get_channel(&egress.channel_id).await? else {
                let _ = self
                    .deps
                    .channels
                    .update_delivery_attempt(in_progress.failed("channel missing", now))
                    .await?;
                result.failed += 1;
                continue;
            };

            let adapter = build_channel_adapter(&channel.adapter_id, &channel.kind);
            match adapter.render_outbound(&egress).await {
                Ok(outbound) => {
                    let payload_hash = compute_payload_hash(&outbound.payload_json);
                    let _ = self
                        .deps
                        .channels
                        .update_delivery_attempt(in_progress.sent(payload_hash, now))
                        .await?;
                    result.sent += 1;
                }
                Err(error) => {
                    let message = error.to_string();
                    let max_attempts = in_progress.max_attempts;
                    if in_progress.retry_count + 1 < max_attempts {
                        let _ = self
                            .deps
                            .channels
                            .update_delivery_attempt(in_progress.retry_scheduled(message, now, now))
                            .await?;
                        result.retry_scheduled += 1;
                    } else {
                        let _ = self
                            .deps
                            .channels
                            .update_delivery_attempt(in_progress.degraded(
                                format!(
                                    "retry exhausted after {} attempts: {}",
                                    max_attempts, message
                                ),
                                now,
                            ))
                            .await?;
                        result.degraded += 1;
                    }
                }
            }
        }

        Ok(result)
    }

    pub(crate) async fn tick_channel_transport_delivery(
        &self,
        adapter_id: &str,
        limit: usize,
    ) -> Result<ChannelDeliveryTickResult> {
        self.ensure_builtin_channel_seeds().await?;
        let now = OffsetDateTime::now_utc();
        let attempts = self
            .deps
            .channels
            .list_due_delivery_attempts(now, limit)
            .await?;
        let mut result = ChannelDeliveryTickResult {
            processed_attempts: 0,
            sent: 0,
            retry_scheduled: 0,
            degraded: 0,
            failed: 0,
        };

        for attempt in attempts {
            let Some(egress) = self
                .deps
                .channels
                .get_egress_event(&attempt.egress_event_id)
                .await?
            else {
                result.processed_attempts += 1;
                let _ = self
                    .deps
                    .channels
                    .update_delivery_attempt(attempt.failed("egress event missing", now))
                    .await?;
                result.failed += 1;
                continue;
            };
            let Some(channel) = self.deps.channels.get_channel(&egress.channel_id).await? else {
                result.processed_attempts += 1;
                let _ = self
                    .deps
                    .channels
                    .update_delivery_attempt(attempt.failed("channel missing", now))
                    .await?;
                result.failed += 1;
                continue;
            };
            if channel.adapter_id != adapter_id {
                continue;
            }

            result.processed_attempts += 1;
            let in_progress = self
                .deps
                .channels
                .update_delivery_attempt(attempt.clone().in_progress(now))
                .await?;
            let adapter = build_channel_adapter(&channel.adapter_id, &channel.kind);
            let outbound = match adapter.render_outbound(&egress).await {
                Ok(outbound) => outbound,
                Err(error) => {
                    apply_delivery_failure(
                        self.deps.channels.as_ref(),
                        in_progress,
                        error.to_string(),
                        now,
                        &mut result,
                    )
                    .await?;
                    continue;
                }
            };
            let transport = build_channel_transport(&channel.adapter_id, &channel.kind)?;
            match transport.send_outbound(outbound.clone()).await {
                Ok(outcome) => {
                    let payload_hash = compute_payload_hash(&format!(
                        "{}:{}",
                        outbound.payload_json,
                        outcome.provider_message_id.unwrap_or_default()
                    ));
                    let _ = self
                        .deps
                        .channels
                        .update_delivery_attempt(in_progress.sent(payload_hash, now))
                        .await?;
                    result.sent += 1;
                }
                Err(error) => {
                    apply_delivery_failure(
                        self.deps.channels.as_ref(),
                        in_progress,
                        error.to_string(),
                        now,
                        &mut result,
                    )
                    .await?;
                }
            }
        }

        Ok(result)
    }

    pub(crate) async fn tick_feishu_delivery<F>(
        &self,
        adapter_id: &str,
        limit: usize,
        transport: &F,
    ) -> Result<ChannelDeliveryTickResult>
    where
        F: FeishuOutboundTransportPort + ?Sized,
    {
        let now = OffsetDateTime::now_utc();
        let attempts = self
            .deps
            .channels
            .list_due_delivery_attempts(now, limit)
            .await?;
        let mut result = ChannelDeliveryTickResult {
            processed_attempts: 0,
            sent: 0,
            retry_scheduled: 0,
            degraded: 0,
            failed: 0,
        };

        for attempt in attempts {
            let Some(egress) = self
                .deps
                .channels
                .get_egress_event(&attempt.egress_event_id)
                .await?
            else {
                continue;
            };
            let Some(channel) = self.deps.channels.get_channel(&egress.channel_id).await? else {
                continue;
            };
            if channel.adapter_id != adapter_id || channel.kind != ChannelKind::Feishu {
                continue;
            }

            result.processed_attempts += 1;
            let in_progress = self
                .deps
                .channels
                .update_delivery_attempt(attempt.in_progress(now))
                .await?;

            if channel.state != ChannelState::Enabled {
                mark_feishu_degraded(
                    self.deps.channels.as_ref(),
                    in_progress,
                    zen_agent_domain::FeishuChannelReasonCode::DeliveryConfigMissing,
                    now,
                    &mut result,
                )
                .await?;
                continue;
            }

            let Some(config) = self
                .deps
                .channels
                .get_feishu_channel_config_by_adapter_id(adapter_id)
                .await?
            else {
                mark_feishu_degraded(
                    self.deps.channels.as_ref(),
                    in_progress,
                    zen_agent_domain::FeishuChannelReasonCode::DeliveryConfigMissing,
                    now,
                    &mut result,
                )
                .await?;
                continue;
            };

            if config
                .network_egress_policy_ref
                .as_deref()
                .is_none_or(str::is_empty)
            {
                mark_feishu_degraded(
                    self.deps.channels.as_ref(),
                    in_progress,
                    zen_agent_domain::FeishuChannelReasonCode::DeliveryNetworkEgressDenied,
                    now,
                    &mut result,
                )
                .await?;
                continue;
            }

            let Some(thread) = self
                .deps
                .channels
                .list_thread_bindings(Some(&channel.channel_id))
                .await?
                .into_iter()
                .find(|binding| binding.thread_binding_id == egress.thread_binding_id)
            else {
                mark_feishu_degraded(
                    self.deps.channels.as_ref(),
                    in_progress,
                    zen_agent_domain::FeishuChannelReasonCode::DeliveryBindingUnapproved,
                    now,
                    &mut result,
                )
                .await?;
                continue;
            };
            if thread.state != ChannelThreadBindingState::Active {
                mark_feishu_degraded(
                    self.deps.channels.as_ref(),
                    in_progress,
                    zen_agent_domain::FeishuChannelReasonCode::DeliveryBindingUnapproved,
                    now,
                    &mut result,
                )
                .await?;
                continue;
            }

            let send = transport
                .send_text(FeishuSendTextRequest {
                    adapter_id: adapter_id.to_owned(),
                    config,
                    receive_id_type: "chat_id".to_owned(),
                    receive_id: thread.external_thread_id,
                    text: egress.body_text,
                    timeout_ms: 1_000,
                })
                .await?;
            if send.reason_code == zen_agent_domain::FeishuChannelReasonCode::DeliveryReady {
                let _ = self
                    .deps
                    .channels
                    .update_delivery_attempt(in_progress.sent(send.adapter_payload_hash, now))
                    .await?;
                result.sent += 1;
            } else if send.retryable && in_progress.retry_count + 1 < in_progress.max_attempts {
                let _ = self
                    .deps
                    .channels
                    .update_delivery_attempt(in_progress.retry_scheduled(
                        send.reason_code.as_str(),
                        now,
                        now,
                    ))
                    .await?;
                result.retry_scheduled += 1;
            } else {
                mark_feishu_degraded(
                    self.deps.channels.as_ref(),
                    in_progress,
                    send.reason_code,
                    now,
                    &mut result,
                )
                .await?;
            }
        }

        Ok(result)
    }
}

#[async_trait]
impl ChannelDiagnosticsReader for ChannelService {
    async fn inspect_session_channel_diagnostics(
        &self,
        session_id: &SessionId,
        events: &[RuntimeEventRecord],
    ) -> Result<SessionChannelDiagnosticsInput> {
        let latest_channel_thread = self
            .deps
            .channels
            .list_thread_bindings(None)
            .await
            .unwrap_or_default()
            .into_iter()
            .find(|binding| &binding.session_id == session_id);
        let latest_channel = match latest_channel_thread.as_ref() {
            Some(binding) => self
                .deps
                .channels
                .get_channel(&binding.channel_id)
                .await
                .ok()
                .flatten(),
            None => None,
        };
        let latest_channel_delivery_state = self
            .deps
            .channels
            .list_delivery_attempts(1)
            .await
            .ok()
            .and_then(|mut attempts| attempts.pop())
            .map(|attempt| attempt.state.as_str().to_owned());
        let latest_channel_prompt_evidence = latest_channel_prompt_evidence(events, None);

        Ok(SessionChannelDiagnosticsInput {
            latest_channel_adapter_id: latest_channel.map(|channel| channel.adapter_id),
            latest_channel_thread_id: latest_channel_thread
                .map(|binding| binding.external_thread_id),
            latest_channel_delivery_state,
            latest_channel_message_id: latest_channel_prompt_evidence
                .as_ref()
                .map(|evidence| evidence.external_message_id.clone()),
            latest_channel_user_id: latest_channel_prompt_evidence
                .as_ref()
                .map(|evidence| evidence.external_user_id.clone()),
            latest_channel_identity_binding_id: latest_channel_prompt_evidence
                .as_ref()
                .and_then(|evidence| evidence.identity_binding_id.clone()),
            latest_channel_thread_binding_id: latest_channel_prompt_evidence
                .as_ref()
                .and_then(|evidence| evidence.thread_binding_id.clone()),
            latest_channel_attachment_skipped_reason: latest_channel_prompt_evidence
                .as_ref()
                .and_then(|evidence| evidence.attachment_skipped_reason.clone()),
            latest_channel_ingress_diagnostic_id: latest_channel_prompt_evidence
                .as_ref()
                .and_then(|evidence| evidence.ingress_diagnostic_id.clone()),
            latest_channel_source_event_id: latest_channel_prompt_evidence
                .as_ref()
                .and_then(|evidence| evidence.source_ingress_event_id.clone()),
        })
    }

    async fn read_aggregated_channel_diagnostics(
        &self,
        channel_adapter_id: &str,
    ) -> Result<AggregatedChannelDiagnosticsInput> {
        let Some(channel) = self
            .deps
            .channels
            .get_channel_by_adapter_id(channel_adapter_id)
            .await?
        else {
            return Err(anyhow!("channel not found: {channel_adapter_id}"));
        };
        let latest_channel_delivery_state = self
            .deps
            .channels
            .list_delivery_attempts(1)
            .await
            .ok()
            .and_then(|mut attempts| attempts.pop())
            .map(|attempt| attempt.state.as_str().to_owned());

        Ok(AggregatedChannelDiagnosticsInput {
            channel_adapter_id: channel.adapter_id,
            latest_channel_delivery_state,
        })
    }
}

#[allow(dead_code)]
fn build_channel_snapshot(channel: Channel) -> ChannelSnapshot {
    ChannelSnapshot {
        adapter_id: channel.adapter_id,
        kind: channel.kind.as_str().to_owned(),
        state: channel.state.as_str().to_owned(),
        risk_class: channel.risk_class.as_str().to_owned(),
        capabilities: channel
            .capabilities
            .into_iter()
            .map(|capability| capability.as_str().to_owned())
            .collect(),
    }
}

fn build_channel_thread_binding_snapshot(
    binding: ChannelThreadBinding,
    adapter_id: String,
) -> ChannelThreadBindingSnapshot {
    ChannelThreadBindingSnapshot {
        thread_binding_id: binding.thread_binding_id.0.to_string(),
        adapter_id,
        external_thread_id: binding.external_thread_id,
        session_id: binding.session_id.0.to_string(),
        state: binding.state.as_str().to_owned(),
    }
}

fn build_channel_binding_decision_snapshot(
    decision: ChannelBindingDecision,
    adapter_id: String,
) -> Result<ChannelBindingDecisionSnapshot> {
    Ok(ChannelBindingDecisionSnapshot {
        binding_decision_id: decision.binding_decision_id.0.to_string(),
        adapter_id,
        external_user_id: decision.external_user_id,
        external_thread_id: decision.external_thread_id,
        decision_kind: decision.decision_kind.as_str().to_owned(),
        reason: decision.reason,
        operator_id: decision.operator_id,
        created_at: format_rfc3339(decision.created_at)?,
    })
}

fn build_channel_ingress_diagnostic_snapshot(
    diagnostic: ChannelIngressDiagnostic,
    adapter_id: String,
    binding_state: String,
) -> Result<ChannelIngressDiagnosticSnapshot> {
    Ok(ChannelIngressDiagnosticSnapshot {
        ingress_diagnostic_id: diagnostic.ingress_diagnostic_id.0.to_string(),
        adapter_id,
        external_message_id: diagnostic.external_message_id,
        external_thread_id: diagnostic.external_thread_id,
        external_user_id: diagnostic.external_user_id,
        binding_state,
        duplicate_reason: diagnostic.duplicate_reason,
        out_of_order_reason: diagnostic.out_of_order_reason,
        attachment_skipped_reason: diagnostic.attachment_skipped_reason,
        payload_hash: diagnostic.payload_hash,
        cursor: diagnostic.cursor,
        received_at: format_rfc3339(diagnostic.received_at)?,
        normalized_at: format_rfc3339(diagnostic.normalized_at)?,
        binding_decision_id: diagnostic.binding_decision_id.map(|id| id.0.to_string()),
    })
}

fn derive_binding_state(
    identity_binding: Option<&ChannelIdentityBinding>,
    thread_binding: Option<&ChannelThreadBinding>,
) -> String {
    if matches!(
        thread_binding.map(|binding| &binding.state),
        Some(ChannelThreadBindingState::Rejected)
    ) || matches!(
        identity_binding.map(|binding| &binding.state),
        Some(ChannelIdentityBindingState::Rejected)
    ) {
        return "REJECTED".to_owned();
    }
    if matches!(
        thread_binding.map(|binding| &binding.state),
        Some(ChannelThreadBindingState::Active)
    ) && matches!(
        identity_binding.map(|binding| &binding.state),
        Some(ChannelIdentityBindingState::Active)
    ) {
        return "ACTIVE".to_owned();
    }
    if identity_binding.is_some() || thread_binding.is_some() {
        return "REVIEW_NEEDED".to_owned();
    }
    "UNBOUND".to_owned()
}

fn detect_attachment_skipped_reason(attachments_json: &str) -> Option<String> {
    let attachments = serde_json::from_str::<serde_json::Value>(attachments_json).ok()?;
    let array = attachments.as_array()?;
    for attachment in array {
        let content_type = attachment
            .get("content_type")
            .and_then(|value| value.as_str())
            .unwrap_or("");
        if matches!(
            content_type,
            "application/octet-stream" | "image/png" | "image/jpeg"
        ) {
            return Some(format!("unsupported attachment: {content_type}"));
        }
    }
    None
}

async fn apply_delivery_failure<G: ChannelStorePort + ?Sized>(
    channel_store: &G,
    in_progress: DeliveryAttempt,
    message: String,
    now: OffsetDateTime,
    result: &mut ChannelDeliveryTickResult,
) -> Result<()> {
    let max_attempts = in_progress.max_attempts;
    if in_progress.retry_count + 1 < max_attempts {
        let _ = channel_store
            .update_delivery_attempt(in_progress.retry_scheduled(message, now, now))
            .await?;
        result.retry_scheduled += 1;
    } else {
        let _ = channel_store
            .update_delivery_attempt(in_progress.degraded(
                format!(
                    "retry exhausted after {} attempts: {}",
                    max_attempts, message
                ),
                now,
            ))
            .await?;
        result.degraded += 1;
    }
    Ok(())
}

async fn mark_feishu_degraded<G: ChannelStorePort + ?Sized>(
    channel_store: &G,
    in_progress: DeliveryAttempt,
    reason_code: zen_agent_domain::FeishuChannelReasonCode,
    now: OffsetDateTime,
    result: &mut ChannelDeliveryTickResult,
) -> Result<()> {
    let _ = channel_store
        .update_delivery_attempt(in_progress.degraded(reason_code.as_str(), now))
        .await?;
    result.degraded += 1;
    Ok(())
}

#[allow(dead_code)]
fn build_channel_adapter(
    adapter_id: &str,
    kind: &ChannelKind,
) -> Box<dyn ChannelAdapterPort + Send + Sync> {
    match kind {
        ChannelKind::Feishu => Box::new(FeishuChannelAdapter::new(adapter_id)),
        ChannelKind::Email => Box::new(EmailChannelAdapter::new(adapter_id)),
    }
}

fn build_channel_transport(
    adapter_id: &str,
    kind: &ChannelKind,
) -> Result<Box<dyn ChannelTransportPort + Send + Sync>> {
    match kind {
        ChannelKind::Email => Ok(Box::new(EmailChannelAdapter::new(adapter_id))),
        ChannelKind::Feishu => Err(anyhow!(
            "transport pilot not enabled for channel: {adapter_id}"
        )),
    }
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;
    use zen_agent_domain::{ChannelPromptEvidenceRecordedPayload, TaskId};

    use super::*;
    use crate::{app::test_support::RuntimeTestBuilder, channel::api::ChannelBindingReviewRequest};

    struct ChannelServiceUnitFixture {
        app: crate::ZenAgentApp,
        external_thread_id: String,
        thread_binding_id: ChannelThreadBindingId,
    }

    #[tokio::test]
    async fn task_completion_delivery_is_idempotent_per_task() -> anyhow::Result<()> {
        let fixture = build_channel_service_unit_fixture().await?;
        let task_id = TaskId(Uuid::new_v4());
        let evidence = ChannelPromptEvidenceRecordedPayload {
            task_id: task_id.0.to_string(),
            adapter_id: "email.default".to_owned(),
            channel_kind: "EMAIL".to_owned(),
            risk_class: "ASYNC_PERSONAL".to_owned(),
            external_message_id: "m2-idempotent-msg".to_owned(),
            external_thread_id: fixture.external_thread_id.clone(),
            external_user_id: "pilot@example.com".to_owned(),
            identity_binding_id: None,
            thread_binding_id: Some(fixture.thread_binding_id.0.to_string()),
            binding_state: "ACTIVE".to_owned(),
            attachment_skipped_reason: None,
            ingress_diagnostic_id: None,
            source_ingress_event_id: None,
        };

        let first = fixture
            .app
            .architecture()
            .channel_service()
            .queue_channel_task_completion_delivery(
                task_id.clone(),
                evidence.clone(),
                "final assistant reply".to_owned(),
            )
            .await?;
        let second = fixture
            .app
            .architecture()
            .channel_service()
            .queue_channel_task_completion_delivery(
                task_id,
                evidence,
                "final assistant reply".to_owned(),
            )
            .await?;

        let first = first.expect("first queue");
        let second = second.expect("second queue returns existing link");
        assert_eq!(first.delivery_attempt_id, second.delivery_attempt_id);
        assert_eq!(
            fixture
                .app
                .channel()
                .list_channel_delivery_attempts(10)
                .await?
                .len(),
            1
        );
        Ok(())
    }

    async fn build_channel_service_unit_fixture() -> anyhow::Result<ChannelServiceUnitFixture> {
        let app = RuntimeTestBuilder::sqlite().build_app().await?;
        app.channel().ensure_builtin_channel_seeds().await?;
        app.channel()
            .enable_channel_by_adapter_id("email.default")
            .await?;
        let external_thread_id = "subject:m2-idempotent".to_owned();
        app.channel()
            .approve_channel_binding(ChannelBindingReviewRequest {
                adapter_id: "email.default".to_owned(),
                external_user_id: "pilot@example.com".to_owned(),
                external_thread_id: external_thread_id.clone(),
                workspace_id: "default".to_owned(),
                session_id: None,
                reason: "approve idempotency fixture".to_owned(),
                operator_id: "operator:test".to_owned(),
            })
            .await?;
        let binding = app
            .channel()
            .list_channel_thread_bindings(Some("email.default"))
            .await?
            .into_iter()
            .find(|binding| binding.external_thread_id == external_thread_id)
            .expect("fixture thread binding");

        Ok(ChannelServiceUnitFixture {
            app,
            external_thread_id,
            thread_binding_id: ChannelThreadBindingId(Uuid::parse_str(
                &binding.thread_binding_id,
            )?),
        })
    }
}
