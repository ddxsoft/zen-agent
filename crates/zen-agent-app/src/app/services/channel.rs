use std::sync::Arc;

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    Channel, ChannelBindingDecision, ChannelCapability, ChannelId, ChannelIdentityBinding,
    ChannelIdentityBindingState, ChannelIngressDiagnostic, ChannelKind,
    ChannelPromptEvidenceRecordedPayload, ChannelRiskClass, ChannelState, ChannelThreadBinding,
    ChannelThreadBindingState, FeishuChannelConfig, RuntimeEventRecord, SessionId,
    SessionLifecycleState, SessionRecord, TaskId,
};
use zen_agent_ports::{
    ChannelCheckHandle, ChannelDeliveryGovernanceStatePort, ChannelInboundHandle,
    ChannelPairingStorePort, ChannelStorePort, ChannelTraceQuery, ChannelTraceStorePort,
    ChannelTransportRegistryPort, CredentialPoolPort, ExtensionCatalogPort,
    FeishuCallbackVerifierPort, GatewayBindingStorePort,
};

use crate::{
    app::{
        contracts::{
            AggregatedChannelDiagnosticsInput, ChannelControlSessionPort,
            ChannelDeliverySourceAuthorizationPort, ChannelDiagnosticsReader,
            ChannelSessionResolver, ChannelTaskReader, SessionChannelDiagnosticsInput,
            StewardshipChannelReader,
        },
        core_types::{GatewayIngressContext, PreparedSubmitForSessionInput, PromptExecutionMode},
    },
    channel::{
        api::{
            ChannelBindingReviewRequest, ChannelIngressRequest, ChannelIngressResult,
            ConfigureChannelDeliveryGovernanceRequest, ConfigureChannelImControlsRequest,
            ConfigureChannelPairingRequest, FeishuCallbackIngressRequest,
            FeishuCallbackIngressResult, FeishuTransportCheckRequest, GatewaySubmitPromptResult,
            SubmitChannelPairingRequest,
        },
        snapshot::{
            ChannelBindingDecisionSnapshot, ChannelDeliveryAttemptSnapshot,
            ChannelDeliveryTickResult, ChannelDeliveryWorkerStatusSnapshot,
            ChannelIdentityBindingSnapshot, ChannelIngressDiagnosticSnapshot,
            ChannelPairingSnapshot, ChannelSnapshot, ChannelThreadBindingSnapshot,
            ChannelTraceListItemSnapshot, ChannelTraceSnapshot, ChannelTransportPollSnapshot,
            ChannelTransportTestSnapshot, FeishuTransportCheckSnapshot,
            QueuedChannelDeliverySnapshot,
        },
        workflow::{
            binding as binding_workflow, control as control_workflow,
            delivery as delivery_workflow, feishu_callback as feishu_callback_workflow,
            feishu_transport_check as feishu_transport_check_workflow, ingress as ingress_workflow,
            pairing as pairing_workflow, stream as stream_workflow, trace as trace_workflow,
        },
    },
    session::{api::SubmitPromptResult, workflow::skill_attachment::SkillAttachmentResolution},
    shared::time::{format_optional_timestamp, format_rfc3339},
    task::diagnostics::latest_channel_prompt_evidence,
};

pub(crate) use crate::channel::workflow::ingress::{
    ChannelIngressPromptSubmit, ChannelIngressWorkflowStep,
};

#[derive(Clone)]
pub(crate) struct ChannelServiceDeps {
    pub team_identity: Option<Arc<dyn zen_agent_ports::TeamIdentityStorePort>>,
    pub team_feishu: Option<zen_agent_core::FeishuProfileConfig>,
    pub gateway_bindings: Arc<dyn GatewayBindingStorePort>,
    pub channels: Arc<dyn ChannelStorePort>,
    pub channel_pairings: Arc<dyn ChannelPairingStorePort>,
    pub channel_traces: Arc<dyn ChannelTraceStorePort>,
    pub delivery_governance: Arc<dyn ChannelDeliveryGovernanceStatePort>,
    pub delivery_source_authorization: Arc<dyn ChannelDeliverySourceAuthorizationPort>,
    pub credential_pool: Option<Arc<dyn CredentialPoolPort>>,
    pub sessions: Arc<dyn ChannelSessionResolver>,
    pub control_sessions: Arc<dyn ChannelControlSessionPort>,
    pub tasks: Arc<dyn ChannelTaskReader>,
    pub extension_catalog: Arc<dyn ExtensionCatalogPort>,
    pub transport_registry: Arc<dyn ChannelTransportRegistryPort>,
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
    /// Single control plane: serialize receipt claiming and first route creation,
    /// releasing before model execution. The database retains restart dedupe.
    ingress_lock: Arc<tokio::sync::Mutex<()>>,
    session_submissions: Arc<
        std::sync::Mutex<
            std::collections::HashMap<SessionId, std::sync::Weak<tokio::sync::Mutex<()>>>,
        >,
    >,
}

#[async_trait]
pub(crate) trait ChannelIngressPromptSubmitExecutionPort: Send + Sync {
    async fn resolve_channel_ingress_skill_attachments(
        &self,
        session: &SessionRecord,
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
        session: &SessionRecord,
        skill_names: &[String],
    ) -> Result<SkillAttachmentResolution>;

    async fn execute_gateway_prepared_submit(
        &self,
        input: PreparedSubmitForSessionInput,
    ) -> Result<SubmitPromptResult>;
}

#[derive(Debug, Clone)]
pub(crate) struct ChannelTransportPollWorkflow {
    pub snapshot: ChannelTransportPollSnapshot,
    pub prompt_submits: Vec<ChannelIngressPromptSubmit>,
}

#[derive(Debug, Clone)]
pub(crate) enum FeishuCallbackIngressWorkflowStep {
    SubmitApproval(
        zen_agent_domain::FeishuCallbackNormalizedCardAction,
        zen_agent_domain::FeishuCallbackReceipt,
    ),
    Complete(FeishuCallbackIngressResult),
    SubmitPrompt(ChannelIngressPromptSubmit),
    SubmitIngress(ChannelIngressRequest),
}

#[allow(dead_code)]
impl ChannelService {
    pub(crate) async fn authorize_approval_channel(
        &self,
        session: &SessionRecord,
        evidence: &crate::channel::snapshot::ChannelPromptEvidenceSnapshot,
    ) -> Result<()> {
        const DENIED: &str = "approval.channel_binding_changed";
        let channels = &self.deps.channels;
        let channel = channels
            .get_channel_by_adapter_id(&evidence.adapter_id)
            .await?
            .ok_or_else(|| anyhow!(DENIED))?;
        anyhow::ensure!(
            channel.state == ChannelState::Enabled
                && channel.kind.as_str() == evidence.channel_kind
                && channel.risk_class.as_str() == evidence.risk_class
                && evidence.binding_state == "ACTIVE",
            DENIED
        );
        let route = if let Some(profile) = &self.deps.team_feishu {
            let identity = zen_agent_domain::ExternalIdentity::feishu(
                &profile.app_id,
                &profile.tenant_key,
                &evidence.external_user_id,
            )?;
            let actor = self.deps.sessions.resolve_channel_actor(&identity).await?;
            anyhow::ensure!(
                actor.user_id() == session.owner_id
                    && evidence.identity_binding_id.is_none()
                    && self
                        .deps
                        .sessions
                        .get_channel_session_for_actor(&actor, &session.session_id)
                        .await?
                        .is_some(),
                DENIED
            );
            ingress_workflow::actor_thread_route(
                &evidence.adapter_id,
                &evidence.external_thread_id,
                &actor,
            )?
        } else {
            let binding = channels
                .get_identity_binding(&channel.channel_id, &evidence.external_user_id)
                .await?
                .ok_or_else(|| anyhow!(DENIED))?;
            anyhow::ensure!(
                session.owner_id == zen_agent_domain::UserId::local_single_user()
                    && binding.workspace_id == session.workspace_id
                    && binding.state == ChannelIdentityBindingState::Active
                    && evidence.identity_binding_id.as_deref()
                        == Some(binding.identity_binding_id.0.to_string().as_str()),
                DENIED
            );
            evidence.external_thread_id.clone()
        };
        let thread = channels
            .get_thread_binding(&channel.channel_id, &route)
            .await?
            .ok_or_else(|| anyhow!(DENIED))?;
        anyhow::ensure!(
            thread.state == ChannelThreadBindingState::Active
                && thread.workspace_id == session.workspace_id
                && thread.session_id == session.session_id
                && evidence.thread_binding_id.as_deref()
                    == Some(thread.thread_binding_id.0.to_string().as_str()),
            DENIED
        );
        Ok(())
    }

    pub(crate) fn new(deps: ChannelServiceDeps) -> Self {
        Self {
            deps,
            ingress_lock: Arc::new(tokio::sync::Mutex::new(())),
            session_submissions: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
        }
    }

    pub(crate) const fn service_name(&self) -> &'static str {
        "channel"
    }

    pub(crate) async fn inspect_channel_trace(
        &self,
        channel_trace_id: &str,
    ) -> Result<ChannelTraceSnapshot> {
        let channel_trace_id = zen_agent_domain::ChannelTraceId(Uuid::parse_str(channel_trace_id)?);
        trace_workflow::inspect_channel_trace_snapshot(
            self.deps.channel_traces.as_ref(),
            &channel_trace_id,
        )
        .await
    }

    pub(crate) async fn list_channel_traces(
        &self,
        adapter_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<ChannelTraceListItemSnapshot>> {
        let channel_id = if let Some(adapter_id) = adapter_id {
            let Some(channel) = self
                .deps
                .channels
                .get_channel_by_adapter_id(adapter_id)
                .await?
            else {
                return Ok(Vec::new());
            };
            Some(channel.channel_id)
        } else {
            None
        };
        trace_workflow::list_channel_trace_snapshots(
            self.deps.channel_traces.as_ref(),
            ChannelTraceQuery { channel_id, limit },
        )
        .await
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
            .resolve_gateway_skill_attachments(&session, &skill_names)
            .await?;
        let applied_skills = skill_resolution
            .attached
            .iter()
            .filter(|attachment| attachment.source != "lifecycle")
            .map(|attachment| attachment.skill_name.clone())
            .collect();

        let result = executor
            .execute_gateway_prepared_submit(PreparedSubmitForSessionInput {
                ingress: crate::session::api::TrustedIngressContext::unclassified(),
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
                reserved_task_id: None,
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
        // Queue only same-session submissions. Do not hold the global receipt
        // lock during model execution, or serialize unrelated team members.
        let mut ingress = crate::TrustedIngressContext::channel();
        let _submission_guard = if let Some(profile) = &self.deps.team_feishu {
            let slot = {
                let mut slots = self
                    .session_submissions
                    .lock()
                    .map_err(|_| anyhow!("team.channel.submission_lock_unavailable"))?;
                slots.retain(|_, slot| slot.strong_count() > 0);
                let slot = slots
                    .get(&prepared.session.session_id)
                    .and_then(std::sync::Weak::upgrade)
                    .unwrap_or_else(|| Arc::new(tokio::sync::Mutex::new(())));
                slots.insert(prepared.session.session_id.clone(), Arc::downgrade(&slot));
                slot
            };
            let guard = slot.lock_owned().await;
            let identity = zen_agent_domain::ExternalIdentity::feishu(
                &profile.app_id,
                &profile.tenant_key,
                &prepared.channel_evidence.external_user_id,
            )?;
            let actor = self.deps.sessions.resolve_channel_actor(&identity).await?;
            self.deps
                .sessions
                .get_channel_session_for_actor(&actor, &prepared.session.session_id)
                .await?
                .ok_or_else(|| anyhow!("team.channel.session_not_found"))?;
            ingress = ingress.with_actor(actor)?;
            Some(guard)
        } else {
            None
        };
        let channel_trace_id = prepared.channel_evidence.channel_trace_id.clone();
        let skill_resolution = executor
            .resolve_channel_ingress_skill_attachments(&prepared.session, &prepared.skill_names)
            .await?;
        let result = executor
            .execute_channel_ingress_prepared_submit(PreparedSubmitForSessionInput {
                ingress,
                session: prepared.session,
                prompt_text: prepared.prompt_text,
                skill_resolution,
                gateway_ingress: Some(prepared.gateway_ingress),
                channel_evidence: Some(prepared.channel_evidence),
                prompt_mode: PromptExecutionMode::Normal,
                reserved_task_id: None,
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
            channel_trace_id,
            session_id: result.session_id,
            task_id: result.task_id,
            task_lifecycle_state: result.task_lifecycle_state,
            created_session: false,
            duplicate_ingress: false,
            binding_state: "ACTIVE".to_owned(),
            binding_decision_id: prepared.binding_decision_id,
            ingress_diagnostic_id: Some(prepared.ingress_diagnostic_id),
            duplicate_reason: None,
            command_kind: None,
            command_outcome: None,
            response_queue_failed: false,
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

    pub(crate) async fn set_channel_enabled_for_actor(
        &self,
        actor: &zen_agent_domain::ActorContext,
        adapter_id: &str,
        enabled: bool,
    ) -> Result<ChannelSnapshot> {
        let store = self
            .deps
            .team_identity
            .as_ref()
            .ok_or_else(|| anyhow!("team.admin.required"))?;
        let user = store
            .get_user(&actor.user_id())
            .await?
            .ok_or_else(|| anyhow!("team.admin.required"))?;
        anyhow::ensure!(
            user.enabled
                && user.org_role == zen_agent_domain::OrgRole::Admin
                && actor.user_id() != zen_agent_domain::UserId::local_single_user()
                && actor.on_behalf_of().is_none(),
            "team.admin.required"
        );
        self.set_channel_enabled_by_adapter_id(adapter_id, enabled)
            .await
    }

    pub(crate) async fn enable_channel_by_adapter_id(
        &self,
        adapter_id: &str,
    ) -> Result<ChannelSnapshot> {
        anyhow::ensure!(self.deps.team_identity.is_none(), "team.actor.required");
        self.set_channel_enabled_by_adapter_id(adapter_id, true)
            .await
    }

    pub(crate) async fn disable_channel_by_adapter_id(
        &self,
        adapter_id: &str,
    ) -> Result<ChannelSnapshot> {
        anyhow::ensure!(self.deps.team_identity.is_none(), "team.actor.required");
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
        let Some(handle) = self
            .deps
            .transport_registry
            .resolve_check_transport(&channel.adapter_id)
            .await?
        else {
            return Err(anyhow!("channel.registry.check_unsupported: {adapter_id}"));
        };
        let result = match handle {
            ChannelCheckHandle::ChannelTransport(transport) => transport.test_transport().await?,
            ChannelCheckHandle::Feishu(_) => {
                return Err(anyhow!(
                    "channel.registry.generic_check_unsupported_for_feishu: {adapter_id}"
                ));
            }
        };
        Ok(ChannelTransportTestSnapshot {
            adapter_id: result.adapter_id,
            status: result.status,
            details: result.details,
            checked_at: result.checked_at,
        })
    }

    pub(crate) async fn configure_channel_delivery_governance(
        &self,
        request: ConfigureChannelDeliveryGovernanceRequest,
    ) -> Result<zen_agent_domain::ChannelDeliveryGovernancePolicy> {
        let channel = self
            .deps
            .channels
            .get_channel_by_adapter_id(&request.adapter_id)
            .await?
            .ok_or_else(|| anyhow!("channel adapter not found: {}", request.adapter_id))?;
        self.deps
            .delivery_governance
            .upsert_channel_delivery_governance_policy(
                &channel.channel_id,
                request.policy,
                OffsetDateTime::now_utc(),
            )
            .await
    }

    pub(crate) async fn configure_channel_im_controls(
        &self,
        request: ConfigureChannelImControlsRequest,
    ) -> Result<ChannelSnapshot> {
        control_workflow::configure_channel_im_controls(self.deps.channels.as_ref(), request).await
    }

    pub(crate) async fn configure_channel_pairing(
        &self,
        request: ConfigureChannelPairingRequest,
    ) -> Result<ChannelSnapshot> {
        anyhow::ensure!(
            self.deps.team_feishu.is_none(),
            "team.channel.legacy_binding_disabled"
        );
        pairing_workflow::configure_channel_pairing(self.deps.channels.as_ref(), request).await
    }

    pub(crate) async fn submit_channel_pairing(
        &self,
        request: SubmitChannelPairingRequest,
    ) -> Result<ChannelPairingSnapshot> {
        anyhow::ensure!(
            self.deps.team_feishu.is_none(),
            "team.channel.legacy_binding_disabled"
        );
        pairing_workflow::submit_channel_pairing(
            self.deps.channels.as_ref(),
            self.deps.channel_pairings.as_ref(),
            self.deps.credential_pool.as_deref(),
            request,
        )
        .await
    }

    pub(crate) async fn list_channel_pairing_challenges(
        &self,
        adapter_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<ChannelPairingSnapshot>> {
        pairing_workflow::list_channel_pairing_challenges(
            self.deps.channels.as_ref(),
            self.deps.channel_pairings.as_ref(),
            adapter_id,
            limit,
        )
        .await
    }

    pub(crate) async fn submit_channel_ingress(
        &self,
        request: ChannelIngressRequest,
    ) -> Result<ChannelIngressWorkflowStep> {
        anyhow::ensure!(
            self.deps.team_feishu.is_none(),
            "team.channel.verified_callback_required"
        );
        ingress_workflow::submit_channel_ingress(
            self.deps.channels.as_ref(),
            self.deps.channel_pairings.as_ref(),
            self.deps.channel_traces.as_ref(),
            self.deps.credential_pool.as_deref(),
            self.deps.sessions.as_ref(),
            self.deps.tasks.as_ref(),
            self.deps.control_sessions.as_ref(),
            request,
            None,
        )
        .await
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

        let Some(ChannelInboundHandle::ChannelTransport(transport)) = self
            .deps
            .transport_registry
            .resolve_inbound_transport(&channel.adapter_id)
            .await?
        else {
            return Err(anyhow!(
                "channel.registry.inbound_unsupported: {}",
                channel.adapter_id
            ));
        };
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
        let _guard = if self.deps.team_feishu.is_some() {
            Some(self.ingress_lock.lock().await)
        } else {
            None
        };
        match feishu_callback_workflow::prepare_callback_ingress(
            self.deps.channels.as_ref(),
            request,
            verifier,
        )
        .await?
        {
            feishu_callback_workflow::FeishuCallbackWorkflowStep::SubmitApproval(
                event,
                receipt,
            ) => Ok(FeishuCallbackIngressWorkflowStep::SubmitApproval(
                event, receipt,
            )),
            feishu_callback_workflow::FeishuCallbackWorkflowStep::Complete(result) => {
                Ok(FeishuCallbackIngressWorkflowStep::Complete(result))
            }
            feishu_callback_workflow::FeishuCallbackWorkflowStep::SubmitIngress(
                request,
                identity,
            ) => {
                if let Some(profile) = &self.deps.team_feishu {
                    let identity =
                        identity.ok_or_else(|| anyhow!("team.channel.verified_scope_required"))?;
                    let expected = zen_agent_domain::ExternalIdentity::feishu(
                        &profile.app_id,
                        &profile.tenant_key,
                        &request.external_user_id,
                    )?;
                    anyhow::ensure!(
                        identity == expected && request.adapter_id == "feishu.default",
                        "team.channel.identity_scope_mismatch"
                    );
                    let actor = self.deps.sessions.resolve_channel_actor(&identity).await?;
                    match ingress_workflow::submit_channel_ingress(
                        self.deps.channels.as_ref(),
                        self.deps.channel_pairings.as_ref(),
                        self.deps.channel_traces.as_ref(),
                        self.deps.credential_pool.as_deref(),
                        self.deps.sessions.as_ref(),
                        self.deps.tasks.as_ref(),
                        self.deps.control_sessions.as_ref(),
                        request,
                        Some(&actor),
                    )
                    .await?
                    {
                        ChannelIngressWorkflowStep::Complete(result) => {
                            Ok(FeishuCallbackIngressWorkflowStep::Complete(
                                feishu_callback_workflow::accepted_from_ingress(result),
                            ))
                        }
                        ChannelIngressWorkflowStep::SubmitPrompt(prepared) => {
                            Ok(FeishuCallbackIngressWorkflowStep::SubmitPrompt(prepared))
                        }
                    }
                } else {
                    Ok(FeishuCallbackIngressWorkflowStep::SubmitIngress(request))
                }
            }
        }
    }

    pub(crate) async fn upsert_feishu_channel_config(
        &self,
        config: FeishuChannelConfig,
    ) -> Result<FeishuChannelConfig> {
        anyhow::ensure!(
            self.deps.team_feishu.is_none(),
            "team.channel.profile_managed"
        );
        self.deps
            .channels
            .upsert_feishu_channel_config(config)
            .await
    }

    pub(crate) async fn run_feishu_transport_check(
        &self,
        request: FeishuTransportCheckRequest,
    ) -> Result<FeishuTransportCheckSnapshot> {
        feishu_transport_check_workflow::run_feishu_transport_check(
            self.deps.channels.as_ref(),
            request,
            self.deps.transport_registry.as_ref(),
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
        anyhow::ensure!(
            self.deps.team_feishu.is_none(),
            "team.channel.legacy_binding_disabled"
        );
        binding_workflow::reject_channel_binding(self.deps.channels.as_ref(), request).await
    }

    pub(crate) async fn approve_channel_binding(
        &self,
        request: ChannelBindingReviewRequest,
    ) -> Result<ChannelBindingDecisionSnapshot> {
        anyhow::ensure!(
            self.deps.team_feishu.is_none(),
            "team.channel.legacy_binding_disabled"
        );
        binding_workflow::approve_channel_binding(
            self.deps.channels.as_ref(),
            self.deps.sessions.as_ref(),
            request,
        )
        .await
    }

    pub(crate) async fn reset_channel_identity_binding(
        &self,
        binding_id: &str,
        reason: String,
        operator_id: String,
    ) -> Result<Option<ChannelIdentityBindingSnapshot>> {
        anyhow::ensure!(
            self.deps.team_feishu.is_none(),
            "team.channel.legacy_binding_disabled"
        );
        binding_workflow::reset_channel_identity_binding(
            self.deps.channels.as_ref(),
            binding_id,
            reason,
            operator_id,
        )
        .await
    }

    pub(crate) async fn reset_channel_thread_binding(
        &self,
        binding_id: &str,
        reason: String,
        operator_id: String,
    ) -> Result<Option<ChannelThreadBindingSnapshot>> {
        anyhow::ensure!(
            self.deps.team_feishu.is_none(),
            "team.channel.legacy_binding_disabled"
        );
        binding_workflow::reset_channel_thread_binding(
            self.deps.channels.as_ref(),
            binding_id,
            reason,
            operator_id,
        )
        .await
    }

    pub(crate) async fn rebind_channel_thread(
        &self,
        binding_id: &str,
        session_id: &str,
        workspace_id: String,
        reason: String,
        operator_id: String,
    ) -> Result<Option<ChannelThreadBindingSnapshot>> {
        anyhow::ensure!(
            self.deps.team_feishu.is_none(),
            "team.channel.legacy_binding_disabled"
        );
        binding_workflow::rebind_channel_thread(
            self.deps.channels.as_ref(),
            binding_id,
            session_id,
            workspace_id,
            reason,
            operator_id,
        )
        .await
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
        delivery_workflow::queue_channel_assistant_response(
            self.deps.channels.as_ref(),
            session_id,
            body_text,
        )
        .await
    }

    pub(crate) async fn queue_scheduled_channel_response(
        &self,
        session_id: &str,
        workspace_id: String,
        source_reference_id: String,
        reservation_id: zen_agent_domain::DeliveryAttemptId,
        body_text: String,
    ) -> Result<QueuedChannelDeliverySnapshot> {
        delivery_workflow::queue_scheduled_channel_response(
            self.deps.channels.as_ref(),
            session_id,
            workspace_id,
            source_reference_id,
            reservation_id,
            body_text,
        )
        .await
    }

    pub(crate) async fn queue_delegated_channel_response(
        &self,
        session_id: &str,
        workspace_id: String,
        source_reference_id: String,
        body_text: String,
    ) -> Result<QueuedChannelDeliverySnapshot> {
        delivery_workflow::queue_delegated_channel_response(
            self.deps.channels.as_ref(),
            session_id,
            workspace_id,
            source_reference_id,
            body_text,
        )
        .await
    }
    pub(crate) async fn queue_channel_assistant_response_for_thread(
        &self,
        thread_binding_id: &str,
        body_text: String,
    ) -> Result<QueuedChannelDeliverySnapshot> {
        delivery_workflow::queue_channel_assistant_response_for_thread(
            self.deps.channels.as_ref(),
            thread_binding_id,
            body_text,
        )
        .await
    }

    pub(crate) async fn queue_channel_task_completion_delivery(
        &self,
        task_id: TaskId,
        evidence: ChannelPromptEvidenceRecordedPayload,
        assistant_text: String,
    ) -> Result<Option<QueuedChannelDeliverySnapshot>> {
        delivery_workflow::queue_channel_task_completion_delivery(
            self.deps.channels.as_ref(),
            task_id,
            evidence,
            assistant_text,
        )
        .await
    }

    pub(crate) async fn record_channel_stream_finalized_delivery(
        &self,
        task_id: TaskId,
        evidence: ChannelPromptEvidenceRecordedPayload,
        assistant_text: String,
        adapter_payload_hash: String,
    ) -> Result<Option<QueuedChannelDeliverySnapshot>> {
        delivery_workflow::record_channel_stream_finalized_delivery(
            self.deps.channels.as_ref(),
            task_id,
            evidence,
            assistant_text,
            adapter_payload_hash,
        )
        .await
    }

    pub(crate) async fn queue_channel_stream_fallback_delivery(
        &self,
        task_id: TaskId,
        evidence: ChannelPromptEvidenceRecordedPayload,
        assistant_text: String,
        reason_code: String,
    ) -> Result<Option<QueuedChannelDeliverySnapshot>> {
        delivery_workflow::queue_channel_stream_fallback_delivery(
            self.deps.channels.as_ref(),
            task_id,
            evidence,
            assistant_text,
            reason_code,
        )
        .await
    }

    pub(crate) async fn run_channel_stream_supervisor(
        &self,
        input: stream_workflow::ChannelStreamSupervisorInput,
    ) -> Result<stream_workflow::ChannelStreamSupervisorOutcome> {
        stream_workflow::run_channel_stream_supervisor_with_source_authorization(
            self.deps.channels.clone(),
            self.deps.delivery_governance.clone(),
            self.deps.channel_pairings.clone(),
            self.deps.delivery_source_authorization.clone(),
            self.deps.transport_registry.as_ref(),
            input,
        )
        .await
    }

    pub(crate) async fn begin_channel_stream_supervisor(
        &self,
        task_id: TaskId,
        session_id: SessionId,
        evidence: ChannelPromptEvidenceRecordedPayload,
        config: stream_workflow::ChannelStreamSupervisorConfig,
    ) -> Result<Option<stream_workflow::ChannelStreamSupervisorSession>> {
        stream_workflow::begin_channel_stream_supervisor(
            self.deps.channels.clone(),
            self.deps.delivery_governance.clone(),
            self.deps.channel_pairings.clone(),
            self.deps.delivery_source_authorization.clone(),
            self.deps.transport_registry.as_ref(),
            task_id,
            session_id,
            evidence,
            config,
        )
        .await
    }

    pub(crate) async fn finalize_channel_stream_supervisor(
        &self,
        supervisor: stream_workflow::ChannelStreamSupervisorSession,
        final_text: String,
    ) -> Result<stream_workflow::ChannelStreamSupervisorOutcome> {
        supervisor
            .finalize(self.deps.channels.as_ref(), final_text)
            .await
    }

    pub(crate) async fn abandon_channel_stream_supervisor(
        &self,
        supervisor: stream_workflow::ChannelStreamSupervisorSession,
    ) -> Result<stream_workflow::ChannelStreamSupervisorOutcome> {
        supervisor.abandon().await
    }

    pub(crate) async fn run_channel_stream_supervisor_for_task(
        &self,
        task_id: TaskId,
        session_id: SessionId,
        evidence: ChannelPromptEvidenceRecordedPayload,
        events: Vec<RuntimeEventRecord>,
        assistant_text: String,
        config: stream_workflow::ChannelStreamSupervisorConfig,
    ) -> Result<stream_workflow::ChannelStreamSupervisorOutcome> {
        self.run_channel_stream_supervisor(stream_workflow::ChannelStreamSupervisorInput {
            task_id,
            session_id,
            evidence,
            events,
            final_assistant_text: assistant_text,
            config,
        })
        .await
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
                channel_trace_id: attempt
                    .channel_trace_id
                    .as_ref()
                    .map(|trace_id| trace_id.0.to_string()),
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
                provider_message_id_summary: attempt.provider_message_id_summary,
                governance_decision: attempt.governance_decision,
                governance_reason_code: attempt.governance_reason_code,
                next_eligible_at: attempt.next_eligible_at.map(format_rfc3339).transpose()?,
            });
        }
        Ok(snapshots)
    }

    pub(crate) async fn tick_channel_delivery(
        &self,
        limit: usize,
    ) -> Result<ChannelDeliveryTickResult> {
        delivery_workflow::tick_channel_delivery(
            self.deps.channels.as_ref(),
            self.deps.delivery_governance.as_ref(),
            self.deps.channel_pairings.as_ref(),
            self.deps.delivery_source_authorization.as_ref(),
            self.deps.credential_pool.as_deref(),
            self.deps.transport_registry.as_ref(),
            limit,
        )
        .await
    }

    pub(crate) async fn tick_channel_transport_delivery(
        &self,
        adapter_id: &str,
        limit: usize,
    ) -> Result<ChannelDeliveryTickResult> {
        self.ensure_builtin_channel_seeds().await?;
        delivery_workflow::tick_channel_transport_delivery(
            self.deps.channels.as_ref(),
            self.deps.delivery_governance.as_ref(),
            self.deps.channel_pairings.as_ref(),
            self.deps.delivery_source_authorization.as_ref(),
            self.deps.credential_pool.as_deref(),
            self.deps.transport_registry.as_ref(),
            adapter_id,
            limit,
        )
        .await
    }

    pub(crate) async fn tick_channel_delivery_under_worker_lease(
        &self,
        holder_id: String,
        ttl: time::Duration,
        limit: usize,
        adapter_ids: Vec<String>,
    ) -> Result<ChannelDeliveryWorkerStatusSnapshot> {
        delivery_workflow::tick_channel_delivery_under_worker_lease(
            self.deps.channels.as_ref(),
            self.deps.delivery_governance.as_ref(),
            self.deps.channel_pairings.as_ref(),
            self.deps.delivery_source_authorization.as_ref(),
            self.deps.credential_pool.as_deref(),
            self.deps.transport_registry.as_ref(),
            holder_id,
            ttl,
            limit,
            adapter_ids,
        )
        .await
    }

    pub(crate) async fn inspect_channel_delivery_worker_status(
        &self,
        enabled: bool,
        holder_id: &str,
    ) -> Result<ChannelDeliveryWorkerStatusSnapshot> {
        let record = self
            .deps
            .channels
            .get_channel_delivery_worker_lease(zen_agent_domain::CHANNEL_DELIVERY_WORKER_LEASE_NAME)
            .await?;
        delivery_workflow::channel_delivery_worker_status_from_record(
            enabled,
            false,
            holder_id,
            record,
            "observed".to_owned(),
            None,
        )
    }

    pub(crate) async fn release_channel_delivery_worker_lease(
        &self,
        holder_id: String,
    ) -> Result<()> {
        self.deps
            .channels
            .release_channel_delivery_worker_lease(
                zen_agent_domain::CHANNEL_DELIVERY_WORKER_LEASE_NAME,
                &holder_id,
                OffsetDateTime::now_utc(),
            )
            .await
    }

    pub(crate) async fn tick_feishu_delivery(
        &self,
        adapter_id: &str,
        limit: usize,
    ) -> Result<ChannelDeliveryTickResult> {
        delivery_workflow::tick_feishu_delivery(
            self.deps.channels.as_ref(),
            self.deps.delivery_governance.as_ref(),
            self.deps.channel_pairings.as_ref(),
            self.deps.delivery_source_authorization.as_ref(),
            self.deps.credential_pool.as_deref(),
            self.deps.transport_registry.as_ref(),
            adapter_id,
            limit,
        )
        .await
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
pub(crate) fn build_channel_snapshot(channel: Channel) -> ChannelSnapshot {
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
        im_controls_enabled: channel.im_controls_enabled,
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
        channel_trace_id: diagnostic
            .channel_trace_id
            .map(|trace_id| trace_id.0.to_string()),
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
        degraded_marker: diagnostic.degraded_marker,
        command_kind: diagnostic.command_kind,
        command_outcome: diagnostic.command_outcome,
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

#[cfg(test)]
mod tests {
    use uuid::Uuid;
    use zen_agent_domain::{ChannelPromptEvidenceRecordedPayload, ChannelThreadBindingId, TaskId};

    use crate::{app::test_support::RuntimeTestBuilder, channel::api::ChannelBindingReviewRequest};

    struct ChannelServiceUnitFixture {
        app: crate::ZenAgentApp,
        external_thread_id: String,
        thread_binding_id: ChannelThreadBindingId,
    }

    #[tokio::test]
    async fn approval_rechecks_channel_identity_thread_and_enabled_state() -> anyhow::Result<()> {
        let fixture = build_channel_service_unit_fixture().await?;
        let service = fixture.app.architecture().channel_service();
        let channels = &service.deps.channels;
        let channel = channels
            .get_channel_by_adapter_id("email.default")
            .await?
            .unwrap();
        let user = "pilot@example.com";
        let identity = channels
            .get_identity_binding(&channel.channel_id, user)
            .await?
            .unwrap();
        let thread = channels
            .get_thread_binding(&channel.channel_id, &fixture.external_thread_id)
            .await?
            .unwrap();
        let session = service
            .deps
            .sessions
            .get_channel_session(&thread.session_id)
            .await?
            .unwrap();
        let evidence = crate::channel::snapshot::ChannelPromptEvidenceSnapshot {
            task_id: Uuid::new_v4().to_string(),
            channel_trace_id: None,
            adapter_id: channel.adapter_id,
            channel_kind: channel.kind.as_str().to_owned(),
            risk_class: channel.risk_class.as_str().to_owned(),
            external_message_id: "approval-fixture".into(),
            external_thread_id: fixture.external_thread_id,
            external_user_id: user.into(),
            identity_binding_id: Some(identity.identity_binding_id.0.to_string()),
            thread_binding_id: Some(thread.thread_binding_id.0.to_string()),
            binding_state: "ACTIVE".into(),
            attachment_skipped_reason: None,
            ingress_diagnostic_id: None,
            source_ingress_event_id: None,
            delivery_target: None,
        };
        service
            .authorize_approval_channel(&session, &evidence)
            .await?;
        let mut stale = evidence.clone();
        stale.identity_binding_id = Some(Uuid::new_v4().to_string());
        assert!(service
            .authorize_approval_channel(&session, &stale)
            .await
            .is_err());
        let mut stale = evidence.clone();
        stale.thread_binding_id = Some(Uuid::new_v4().to_string());
        assert!(service
            .authorize_approval_channel(&session, &stale)
            .await
            .is_err());
        fixture
            .app
            .channel()
            .disable_channel_by_adapter_id("email.default")
            .await?;
        assert!(service
            .authorize_approval_channel(&session, &evidence)
            .await
            .is_err());
        Ok(())
    }

    #[tokio::test]
    async fn task_completion_delivery_is_idempotent_per_task() -> anyhow::Result<()> {
        let fixture = build_channel_service_unit_fixture().await?;
        let task_id = TaskId(Uuid::new_v4());
        let evidence = ChannelPromptEvidenceRecordedPayload {
            task_id: task_id.0.to_string(),
            channel_trace_id: None,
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
            delivery_target: Some("email.default:email:subject:m2-idempotent".to_owned()),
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

    #[tokio::test]
    async fn task_completion_uses_thread_binding_id_not_prompt_delivery_target(
    ) -> anyhow::Result<()> {
        let fixture = build_channel_service_unit_fixture().await?;
        let task_id = TaskId(Uuid::new_v4());
        let evidence = ChannelPromptEvidenceRecordedPayload {
            task_id: task_id.0.to_string(),
            channel_trace_id: None,
            adapter_id: "email.default".to_owned(),
            channel_kind: "EMAIL".to_owned(),
            risk_class: "ASYNC_PERSONAL".to_owned(),
            external_message_id: "m2-target-routing-msg".to_owned(),
            external_thread_id: fixture.external_thread_id.clone(),
            external_user_id: "pilot@example.com".to_owned(),
            identity_binding_id: None,
            thread_binding_id: Some(fixture.thread_binding_id.0.to_string()),
            binding_state: "ACTIVE".to_owned(),
            attachment_skipped_reason: None,
            ingress_diagnostic_id: None,
            source_ingress_event_id: None,
            delivery_target: Some("email.default:email:wrong-thread".to_owned()),
        };

        fixture
            .app
            .architecture()
            .channel_service()
            .queue_channel_task_completion_delivery(
                task_id,
                evidence,
                "final assistant reply".to_owned(),
            )
            .await?;

        let attempts = fixture
            .app
            .channel()
            .list_channel_delivery_attempts(10)
            .await?;
        assert_eq!(attempts.len(), 1);
        assert_eq!(
            attempts[0].thread_binding_id,
            fixture.thread_binding_id.0.to_string()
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
            thread_binding_id: ChannelThreadBindingId(Uuid::parse_str(&binding.thread_binding_id)?),
        })
    }
}
