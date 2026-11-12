use std::{
    collections::HashSet,
    sync::{Arc, Mutex},
};

use anyhow::{anyhow, bail, Result};
use async_trait::async_trait;
use serde_json::json;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    evaluate_memory_archivist_threshold, ApprovalRequestId, ApprovalRequestRecord,
    ApprovalRequestState, ApprovalRequiredPayload, ApprovalResolvedPayload, ApprovalSafetyContext,
    AssistantTurnCompletedPayload, BackgroundJobCompletedPayload, BackgroundJobId,
    BackgroundJobLifecycleState, BackgroundJobRecord, BackgroundJobScheduledPayload,
    BackgroundJobStartedPayload, ContextSignalEmittedPayload, MemoryArchivistMode,
    MemoryArchivistPreset, MemoryArchivistThresholdInput, MemoryDepositionDegradedReason,
    MemoryDepositionPolicy, MemoryDepositionRunSummary, RuntimeEventKind, RuntimeEventRecord,
    SchedulerFailureClass, SchedulerMutationOutcome, SchedulerRetryDisposition,
    ScopedApprovalRequestRecord, TaskCreatedPayload, TaskEventId, TaskEventKind, TaskEventRecord,
    TaskId, TaskLifecycleState, TaskRecord, TaskStateChangedPayload, TaskTransitionedPayload,
    ToolCallCompletedPayload, ToolCallLifecycleState, ToolCallRequestedPayload,
    ToolRuntimeContractKind, ToolRuntimeOutcome,
};
use zen_agent_ports::{
    ApprovalDecision, BackgroundJobClaimRequest, BackgroundJobCompletionRequest,
    BackgroundJobFailureRequest, BackgroundJobLeaseRenewRequest, BackgroundJobRecoveryRequest,
    BackgroundJobStorePort, ClaimedBackgroundJob, ConsumePolicyToolOutcome,
    DecideScopedApprovalOutcome, LearningIntentStorePort, LegacyApprovalHistoryReader,
    MemoryDepositionStorePort, MemoryStorePort, SessionStorePort, TaskEventStorePort,
    TaskStorePort, ToolCallStorePort,
};

use crate::{
    app::{
        contracts::{
            ApprovalCommands, ChannelTaskReader, LearningTaskReader, RuntimeEventJournal,
            SessionTaskDiagnosticsInput, TaskCommands, TaskDiagnosticsReader,
        },
        core_types::{
            ApprovalPolicyToolAction, ApprovalResponseResolution, ApprovalResponseResolutionInput,
            ApprovedOutputContinuation, ApprovedToolContinuationPreparation,
            PolicyToolApprovalOutcome, PolicyToolApprovalRequest, RegisteredToolExecutionOutcome,
            RuntimeTaskTransitionOutcome, TaskExecutionState, TaskTransitionInput,
        },
        sandbox_process_bridge::SandboxProcessBridge,
        scoped_approval_handoff::{
            lifecycle_label as scoped_lifecycle_label, scoped_compatibility_projection,
            select_approval_scope, ScopedApprovalHandoff,
        },
    },
    scheduler::background_job::{retry_disposition, retry_due_at, sanitize_scheduler_error},
    scheduler::{
        config::{SchedulerRetryConfig, SchedulerRuntimeConfig, SchedulerWorkerConfig},
        worker::{
            run_with_lease_heartbeat, LeaseBoundWorkOutcome, SchedulerClaimOutcome,
            SchedulerTickSummary,
        },
    },
    session::api::SubmitPromptResult,
    shared::time::format_rfc3339,
    task::{
        api::{ApprovalExpirySweepResult, ExpirePendingApprovalsInput, SchedulerTickResult},
        diagnostics::build_latest_stuck_reason,
        snapshot::{
            build_task_snapshot, ApprovalRequestSnapshot, BackgroundJobSnapshot,
            RememberedApprovalDecisionSnapshot, TaskEventDeltaSnapshot, TaskRuntimeSnapshot,
        },
        workflow::approvals::{build_approval_request_snapshot, parse_policy_tool_approval_action},
        workflow::background_jobs::{
            build_background_job_snapshot, execute_deterministic_background_job,
            persist_background_job_administrative_change,
        },
        workflow::tool_calls::{tool_event_output_projection, tool_runtime_contract_output_json},
    },
};

#[derive(Clone)]
pub(crate) struct TaskServiceDeps {
    pub tasks: Arc<dyn TaskStorePort>,
    pub task_events: Arc<dyn TaskEventStorePort>,
    pub approvals: Arc<dyn LegacyApprovalHistoryReader>,
    pub scoped_approvals: Option<Arc<ScopedApprovalHandoff>>,
    pub policy_tool_approvals:
        Option<Arc<crate::app::policy_tool_approval_handoff::PolicyToolApprovalHandoff>>,
    pub sandbox_process_bridge: Option<Arc<SandboxProcessBridge>>,
    pub sessions: Arc<dyn SessionStorePort>,
    pub tool_calls: Arc<dyn ToolCallStorePort>,
    pub background_jobs: Arc<dyn BackgroundJobStorePort>,
    pub journal: Arc<dyn RuntimeEventJournal>,
    pub memories: Arc<dyn MemoryStorePort>,
    pub memory_deposition: Arc<dyn MemoryDepositionStorePort>,
    pub learning_intents: Arc<dyn LearningIntentStorePort + Send + Sync>,
    pub memory_deposition_policy: MemoryDepositionPolicy,
    pub workspace_root: std::path::PathBuf,
    pub local_approval_profile_id: String,
}

#[derive(Debug, Clone)]
pub(crate) struct TurnCancellationTaskOutcome {
    pub task: TaskRecord,
    pub last_tool_call_id: Option<String>,
    pub next_sequence_no: i64,
}

fn background_job_drives_task_lifecycle(state: &TaskLifecycleState) -> bool {
    matches!(state, TaskLifecycleState::Planned)
}

fn validate_approval_expiry_limit(limit: usize) -> Result<()> {
    if !(1..=100).contains(&limit) {
        return Err(anyhow!("approval.expiry.limit.invalid"));
    }
    Ok(())
}

#[derive(Clone)]
pub(crate) struct TaskService {
    deps: TaskServiceDeps,
    archivist_running: Arc<Mutex<HashSet<String>>>,
}

impl TaskService {
    pub(crate) async fn approval_turn_binding(
        &self,
        approval_request_id: &str,
    ) -> Result<(zen_agent_domain::SessionId, String, Option<TaskId>)> {
        if let Some(policy) = &self.deps.policy_tool_approvals {
            let request_id = zen_agent_domain::ScopedApprovalRequestId::parse(approval_request_id)?;
            if let Some(record) = policy.get_request(&request_id).await? {
                if record.reason_codes.contains("policy_tool_once") {
                    let task = self
                        .deps
                        .tasks
                        .get_task(&record.task_id)
                        .await?
                        .ok_or_else(|| anyhow!("approval.policy_tool.task_missing"))?;
                    let binding = policy
                        .get_binding(&record.request_id)
                        .await?
                        .ok_or_else(|| anyhow!("approval.policy_tool.binding_missing"))?;
                    let session = self
                        .deps
                        .sessions
                        .get_session(&record.session_id)
                        .await?
                        .ok_or_else(|| anyhow!("approval.policy_tool.session_missing"))?;
                    let recoverable = matches!(
                        record.state,
                        zen_agent_domain::ApprovalRequestLifecycle::Pending
                            | zen_agent_domain::ApprovalRequestLifecycle::Approved
                    ) && record.expires_at > OffsetDateTime::now_utc()
                        && task.lifecycle_state == TaskLifecycleState::WaitingApproval
                        && task.session_id == record.session_id
                        && task.turn_id == record.turn_id
                        && task.workspace_id == session.workspace_id
                        && binding.workspace_id == session.workspace_id
                        && binding.authorization_root
                            == std::path::PathBuf::from(&session.authorization_root)
                        && binding.working_directory
                            == std::path::PathBuf::from(&session.working_directory);
                    return Ok((
                        record.session_id,
                        record.turn_id,
                        recoverable.then_some(task.task_id),
                    ));
                }
            }
        }
        if let Some(scoped) = &self.deps.scoped_approvals {
            if let Some(record) = scoped.get_scoped_request(approval_request_id).await? {
                let recoverable_output_task = if record.tool_name
                    == crate::sandbox_execution::BROKERED_OUTPUT_TOOL_NAME
                    && matches!(
                        record.state,
                        zen_agent_domain::ApprovalRequestLifecycle::Pending
                            | zen_agent_domain::ApprovalRequestLifecycle::Approved
                            | zen_agent_domain::ApprovalRequestLifecycle::Consumed
                    )
                    && record.expires_at > OffsetDateTime::now_utc()
                {
                    let binding = scoped
                        .get_pending_output_binding(&record.request_id)
                        .await?;
                    binding.validate_request(&record)?;
                    let task = self
                        .deps
                        .tasks
                        .get_task(&record.task_id)
                        .await?
                        .ok_or_else(|| anyhow!("approval.output.task_missing"))?;
                    let applied_output = if matches!(
                        record.state,
                        zen_agent_domain::ApprovalRequestLifecycle::Approved
                            | zen_agent_domain::ApprovalRequestLifecycle::Consumed
                    ) {
                        scoped.brokered_output_apply_succeeded(&record).await?
                    } else {
                        false
                    };
                    let planned_after_apply =
                        if task.lifecycle_state == TaskLifecycleState::Planned && applied_output {
                            let call = self
                                .deps
                                .tool_calls
                                .get_tool_call(binding.process_tool_call_id())
                                .await?
                                .ok_or_else(|| anyhow!("approval.output.process_call_missing"))?;
                            call.lifecycle_state == ToolCallLifecycleState::Succeeded
                                && call.task_id == task.task_id
                                && call.session_id == task.session_id
                                && call.tool_name == "constrained.snapshot.test"
                                && call.output_json.is_some()
                        } else {
                            false
                        };
                    anyhow::ensure!(
                        (task.lifecycle_state == TaskLifecycleState::WaitingApproval
                            || planned_after_apply)
                            && (record.state
                                != zen_agent_domain::ApprovalRequestLifecycle::Consumed
                                || applied_output)
                            && task.session_id == record.session_id
                            && task.turn_id == record.turn_id,
                        "approval.output.task_binding_mismatch"
                    );
                    Some(task.task_id)
                } else if record.tool_name == "approval.prompt"
                    && matches!(
                        record.state,
                        zen_agent_domain::ApprovalRequestLifecycle::Pending
                            | zen_agent_domain::ApprovalRequestLifecycle::Approved
                            | zen_agent_domain::ApprovalRequestLifecycle::Consumed
                    )
                    && record.expires_at > OffsetDateTime::now_utc()
                {
                    let task = self
                        .deps
                        .tasks
                        .get_task(&record.task_id)
                        .await?
                        .ok_or_else(|| anyhow!("approval.prompt.task_missing"))?;
                    if task.lifecycle_state == TaskLifecycleState::WaitingApproval
                        && task.session_id == record.session_id
                        && task.turn_id == record.turn_id
                    {
                        Some(task.task_id)
                    } else {
                        None
                    }
                } else {
                    None
                };
                return Ok((record.session_id, record.turn_id, recoverable_output_task));
            }
        }
        let approval_request_id = ApprovalRequestId(Uuid::parse_str(approval_request_id)?);
        let approval = self
            .deps
            .approvals
            .get_approval_request(&approval_request_id)
            .await?
            .ok_or_else(|| anyhow!("approval request not found"))?;
        let task = self
            .deps
            .tasks
            .get_task(&approval.task_id)
            .await?
            .ok_or_else(|| anyhow!("task not found for approval request"))?;
        Ok((task.session_id, task.turn_id, None))
    }

    /// Drain consumed policy approvals with an unfinished ToolCall or task.
    /// A terminal call does not prove task settlement completed before a crash.
    pub(crate) async fn reconcile_policy_tool_claims(&self, limit: usize) -> Result<u64> {
        let Some(policy) = self.deps.policy_tool_approvals.as_ref() else {
            return Ok(0);
        };
        let mut reconciled = 0u64;
        loop {
            let batch = policy.list_without_terminal_call(limit).await?;
            if batch.is_empty() {
                break;
            }
            for request in batch {
                let tool_call_id =
                    zen_agent_domain::ToolCallId(uuid::Uuid::parse_str(&request.tool_call_id)?);
                if let Some(mut call) = self.deps.tool_calls.get_tool_call(&tool_call_id).await? {
                    let next = match call.lifecycle_state {
                        ToolCallLifecycleState::Requested => Some(ToolCallLifecycleState::Denied),
                        ToolCallLifecycleState::Running => Some(ToolCallLifecycleState::Failed),
                        _ => None,
                    };
                    if let Some(next) = next {
                        let not_executed = next == ToolCallLifecycleState::Denied;
                        call.lifecycle_state = next;
                        call.output_json = Some(
                            serde_json::json!({
                                "contract_kind": "tool_failed",
                                "status": "AMBIGUOUS",
                                "not_executed": not_executed,
                                "reason_code": "policy_tool_execution_ambiguous",
                            })
                            .to_string(),
                        );
                        call.updated_at = OffsetDateTime::now_utc();
                        self.deps.tool_calls.update_tool_call(call).await?;
                    }
                }
                let Some(task) = self.deps.tasks.get_task(&request.task_id).await? else {
                    continue;
                };
                if matches!(
                    task.lifecycle_state,
                    TaskLifecycleState::Completed
                        | TaskLifecycleState::Failed
                        | TaskLifecycleState::Canceled
                ) {
                    reconciled += 1;
                    continue;
                }
                let mut next_sequence_no =
                    self.deps.journal.list(&request.session_id).await?.len() as i64 + 1;
                self.transition_record_and_runtime_event(
                    &request.session_id,
                    task,
                    TaskLifecycleState::Failed,
                    "policy_tool_execution_ambiguous",
                    &mut next_sequence_no,
                )
                .await?;
                reconciled += 1;
            }
        }
        Ok(reconciled)
    }

    pub(crate) fn new(deps: TaskServiceDeps) -> Self {
        Self {
            deps,
            archivist_running: Arc::new(Mutex::new(HashSet::new())),
        }
    }

    pub(crate) const fn service_name(&self) -> &'static str {
        "task"
    }

    pub(crate) fn dependency_count(&self) -> usize {
        let _ = (
            &self.deps.tasks,
            &self.deps.task_events,
            &self.deps.approvals,
            &self.deps.scoped_approvals,
            &self.deps.sessions,
            &self.deps.background_jobs,
            &self.deps.journal,
            &self.deps.memories,
            &self.deps.memory_deposition,
            &self.deps.learning_intents,
            &self.deps.memory_deposition_policy,
            &self.deps.workspace_root,
            &self.deps.local_approval_profile_id,
        );
        13
    }

    pub(crate) async fn get_task(&self, task_id: String) -> Result<Option<TaskRuntimeSnapshot>> {
        let task_id = TaskId(Uuid::parse_str(&task_id)?);
        let Some(task) = self.deps.tasks.get_task(&task_id).await? else {
            return Ok(None);
        };
        Ok(Some(self.build_runtime_snapshot(task).await?))
    }

    pub(crate) async fn get_task_record(&self, task_id: &TaskId) -> Result<Option<TaskRecord>> {
        self.deps.tasks.get_task(task_id).await
    }

    pub(crate) async fn list_tasks(&self) -> Result<Vec<TaskRuntimeSnapshot>> {
        let mut snapshots = Vec::new();
        for task in self.deps.tasks.list_tasks().await? {
            snapshots.push(self.build_runtime_snapshot(task).await?);
        }
        Ok(snapshots)
    }

    pub(crate) async fn list_session_tasks(
        &self,
        session_id: String,
    ) -> Result<Vec<TaskRuntimeSnapshot>> {
        let session_id = zen_agent_domain::SessionId(Uuid::parse_str(&session_id)?);
        let mut snapshots = Vec::new();
        for task in self.deps.tasks.list_session_tasks(&session_id).await? {
            snapshots.push(self.build_runtime_snapshot(task).await?);
        }
        Ok(snapshots)
    }

    pub(crate) async fn list_task_events(
        &self,
        task_id: String,
    ) -> Result<Vec<TaskEventDeltaSnapshot>> {
        let task_id = TaskId(Uuid::parse_str(&task_id)?);
        self.task_event_snapshots(self.deps.task_events.list_task_events(&task_id).await?)
    }

    pub(crate) async fn list_task_event_records(
        &self,
        task_id: &TaskId,
    ) -> Result<Vec<TaskEventRecord>> {
        self.deps.task_events.list_task_events(task_id).await
    }

    pub(crate) async fn list_task_events_after(
        &self,
        task_id: String,
        after_sequence_no: i64,
    ) -> Result<Vec<TaskEventDeltaSnapshot>> {
        let task_id = TaskId(Uuid::parse_str(&task_id)?);
        self.task_event_snapshots(
            self.deps
                .task_events
                .list_task_events_after(&task_id, after_sequence_no)
                .await?,
        )
    }

    pub(crate) async fn get_approval_request(
        &self,
        approval_request_id: String,
    ) -> Result<Option<ApprovalRequestSnapshot>> {
        if let Some(policy) = &self.deps.policy_tool_approvals {
            let request_id =
                zen_agent_domain::ScopedApprovalRequestId::parse(&approval_request_id)?;
            if let Some(record) = policy.get_request(&request_id).await? {
                if record.reason_codes.contains("policy_tool_once") {
                    return Ok(Some(scoped_compatibility_projection(&record)));
                }
            }
        }
        if let Some(scoped) = &self.deps.scoped_approvals {
            if let Some(record) = scoped.get_scoped_request(&approval_request_id).await? {
                let mut projection = scoped_compatibility_projection(&record);
                if record.tool_name == "approval.prompt" {
                    // Surface the human-facing action the operator confirmed.
                    if let Some(task) = self.deps.tasks.get_task(&record.task_id).await? {
                        if let Some(action) =
                            crate::task::workflow::approvals::parse_approval_prompt(
                                &task.input_text,
                            )
                        {
                            projection.requested_action = action.clone();
                            projection.operator_explanation = Some(action);
                        }
                    }
                }
                if record.tool_name == "native.shell.run" {
                    let events = self.deps.journal.list(&record.session_id).await?;
                    if let Some(command) = matching_shell_approval_command(
                        &events,
                        &approval_request_id,
                        &projection.task_id,
                        &record.session_id,
                        &record.turn_id,
                        &record.tool_call_id,
                    ) {
                        projection.safety_context = Some(ApprovalSafetyContext {
                            command: Some(command),
                            path: None,
                            workspace_root: None,
                            authorization_root: None,
                            working_directory: None,
                            sandbox_profile_name: record.backend.as_str().to_owned(),
                            estimated_tool_units: 0,
                            risk_reason: projection.reason.clone(),
                            pattern_key: String::new(),
                            operator_explanation: projection.requested_action.clone(),
                        });
                    }
                }
                return Ok(Some(projection));
            }
        }
        let approval_request_id = ApprovalRequestId(Uuid::parse_str(&approval_request_id)?);
        let approval = self
            .deps
            .approvals
            .get_approval_request(&approval_request_id)
            .await?;
        Ok(approval.as_ref().map(build_approval_request_snapshot))
    }

    pub(crate) async fn list_remembered_approvals(
        &self,
    ) -> Result<Vec<RememberedApprovalDecisionSnapshot>> {
        self.deps
            .approvals
            .list_remembered_approval_decisions(&self.deps.local_approval_profile_id)
            .await?
            .into_iter()
            .map(|decision| {
                Ok(RememberedApprovalDecisionSnapshot {
                    remembered_approval_id: decision.remembered_approval_id,
                    profile_id: decision.profile_id,
                    pattern_key: decision.pattern_key,
                    decision: decision.decision,
                    note: decision.note,
                    created_at: decision
                        .created_at
                        .format(&time::format_description::well_known::Rfc3339)?,
                })
            })
            .collect()
    }

    pub(crate) async fn revoke_remembered_approval(
        &self,
        remembered_approval_id: String,
    ) -> Result<bool> {
        let _ = remembered_approval_id;
        bail!("approval.legacy_authority_read_only_v0200")
    }

    pub(crate) async fn resolve_approval_response(
        &self,
        input: ApprovalResponseResolutionInput,
        turn_context: Option<crate::session::cancellation::TurnExecutionContext>,
    ) -> Result<ApprovalResponseResolution> {
        if let Some(policy) = &self.deps.policy_tool_approvals {
            let request_id =
                zen_agent_domain::ScopedApprovalRequestId::parse(&input.approval_request_id)?;
            if let Some(record) = policy.get_request(&request_id).await? {
                if record.reason_codes.contains("policy_tool_once") {
                    let scoped =
                        ScopedApprovalHandoff::new(policy.authority(), policy.ttl_policy().clone());
                    return self
                        .resolve_scoped_approval_response(&scoped, record, input, turn_context)
                        .await;
                }
            }
        }
        if let Some(scoped) = &self.deps.scoped_approvals {
            if let Some(record) = scoped
                .get_scoped_request(&input.approval_request_id)
                .await?
            {
                return self
                    .resolve_scoped_approval_response(scoped, record, input, turn_context)
                    .await;
            }
            // Once the v0.20 authority is installed, legacy approvals are
            // historical projections only and cannot authorize new effects.
            bail!("approval.legacy_authority_read_only_v0200");
        }
        bail!("approval.legacy_authority_read_only_v0200")
    }

    async fn resolve_scoped_approval_response(
        &self,
        scoped: &ScopedApprovalHandoff,
        record: ScopedApprovalRequestRecord,
        input: ApprovalResponseResolutionInput,
        turn_context: Option<crate::session::cancellation::TurnExecutionContext>,
    ) -> Result<ApprovalResponseResolution> {
        let trusted_actor = input.ingress.actor().cloned();
        let is_document = record.tool_name == "document.export";
        let is_prompt = record.tool_name == "approval.prompt";
        let policy_binding = match self.deps.policy_tool_approvals.as_ref() {
            Some(handoff) => handoff.get_binding(&record.request_id).await?,
            None => None,
        };
        let is_policy_tool = policy_binding.is_some();
        let task = self
            .deps
            .tasks
            .get_task(&record.task_id)
            .await?
            .ok_or_else(|| anyhow!("task not found for approval request"))?;

        self.deps
            .sessions
            .authorize_execution(&task, trusted_actor.as_ref())
            .await?;
        if let Some(context) = turn_context.as_ref() {
            let session = self
                .deps
                .sessions
                .get_session(&task.session_id)
                .await?
                .ok_or_else(|| anyhow!("session.not_found"))?;
            context.bind_history_ingress(&session, &input.ingress).await;
        }
        if is_document {
            anyhow::ensure!(
                record.origin == zen_agent_domain::ExecutionOrigin::RemoteHttp
                    && record.policy_revision
                        == zen_agent_domain::document_delivery::DOCUMENT_EXECUTION_POLICY
                    && record.legal_scopes
                        == std::collections::BTreeSet::from([
                            zen_agent_domain::ApprovalScope::Once
                        ])
                    && task.session_id == record.session_id
                    && task.turn_id == record.turn_id
                    && task.lifecycle_state == TaskLifecycleState::Completed,
                "approval.document.binding_mismatch"
            );
        }
        let correlations = [
            input.session_id.as_deref(),
            input.turn_id.as_deref(),
            input.tool_call_id.as_deref(),
            input.request_id.as_deref(),
        ];
        let present = correlations.iter().filter(|value| value.is_some()).count();
        if present != 0 {
            anyhow::ensure!(
                present == correlations.len(),
                "approval.correlation.partial"
            );
            anyhow::ensure!(
                input.session_id.as_deref() == Some(record.session_id.0.to_string().as_str())
                    && input.turn_id.as_deref() == Some(record.turn_id.as_str())
                    && input.tool_call_id.as_deref() == Some(record.tool_call_id.as_str()),
                "approval.correlation.mismatch"
            );
        }
        let normalized = input.decision.to_ascii_lowercase();
        let decision = match normalized.as_str() {
            "approve" => ApprovalDecision::Approve,
            "deny" => ApprovalDecision::Deny,
            _ => bail!("unsupported approval decision"),
        };
        if !is_document
            && decision == ApprovalDecision::Approve
            && turn_context
                .as_ref()
                .is_some_and(|context| context.has_terminal_winner())
        {
            bail!("turn.terminal_lost");
        }
        let _approval_phase = if !is_document
            && record.state == zen_agent_domain::ApprovalRequestLifecycle::Pending
        {
            let context = turn_context
                .as_ref()
                .ok_or_else(|| anyhow!("turn.terminal_lost"))?;
            context.checkpoint()?;
            Some(context.enter_phase(crate::session::cancellation::TurnPhase::Approval)?)
        } else {
            None
        };
        let restriction = self
            .deps
            .sessions
            .session_authority_restriction(&record.session_id)
            .await?;
        let approval_source = input.ingress.approval_source();
        let now = OffsetDateTime::now_utc();
        let selected_scope = select_approval_scope(
            input.requested_scope,
            input.remember_for_profile,
            &record.legal_scopes,
        )?;
        let decide_outcome = if is_policy_tool {
            self.deps
                .policy_tool_approvals
                .as_ref()
                .ok_or_else(|| anyhow!("approval.policy_tool.authority_unavailable"))?
                .decide_for_actor(
                    trusted_actor.clone(),
                    &record,
                    decision,
                    selected_scope,
                    approval_source.as_str().to_owned(),
                    input.note.clone(),
                    now,
                )
                .await?
        } else {
            scoped
                .decide_with_scope(
                    &record,
                    decision,
                    selected_scope,
                    input.ingress,
                    restriction,
                    input.note.clone(),
                    now,
                )
                .await?
        };
        let (resolved, newly_resolved) = match decide_outcome {
            DecideScopedApprovalOutcome::Resolved(record) => (record, true),
            DecideScopedApprovalOutcome::AlreadyResolved(record)
                if (decision == ApprovalDecision::Approve
                    && record.state == zen_agent_domain::ApprovalRequestLifecycle::Approved)
                    || (decision == ApprovalDecision::Deny
                        && record.state == zen_agent_domain::ApprovalRequestLifecycle::Denied) =>
            {
                (record, false)
            }
            DecideScopedApprovalOutcome::AlreadyResolved(record)
                if decision == ApprovalDecision::Approve
                    && record.state == zen_agent_domain::ApprovalRequestLifecycle::Consumed =>
            {
                if is_document
                    && record.effective_scope == Some(zen_agent_domain::ApprovalScope::Once)
                    && selected_scope == zen_agent_domain::ApprovalScope::Once
                {
                    (record, false)
                } else if record.tool_name == "approval.prompt"
                    && record.effective_scope == Some(zen_agent_domain::ApprovalScope::Once)
                {
                    // A prompt has no side effects; a retried approve after a
                    // completed consume is idempotent rather than a hard error.
                    (record, false)
                } else {
                    anyhow::ensure!(
                        record.tool_name == crate::sandbox_execution::BROKERED_OUTPUT_TOOL_NAME
                            && record.effective_scope
                                == Some(zen_agent_domain::ApprovalScope::Once)
                            && selected_scope == zen_agent_domain::ApprovalScope::Once
                            && scoped.brokered_output_apply_succeeded(&record).await?,
                        "approval.request.conflict"
                    );
                    let binding = scoped
                        .get_pending_output_binding(&record.request_id)
                        .await?;
                    binding.validate_request(&record)?;
                    anyhow::ensure!(
                        binding.task_id() == &task.task_id
                            && binding.session_id() == &task.session_id,
                        "approval.output.task_binding_mismatch"
                    );
                    (record, false)
                }
            }
            DecideScopedApprovalOutcome::Expired(record) => {
                scoped.discard_registered(&record.request_id.to_string())?;
                bail!("approval.request.conflict")
            }
            DecideScopedApprovalOutcome::AlreadyResolved(_)
            | DecideScopedApprovalOutcome::ScopeUnavailable
            | DecideScopedApprovalOutcome::Conflict => bail!("approval.request.conflict"),
        };
        let session_id = resolved.session_id.clone();
        let mut next_sequence_no = self.deps.journal.list(&session_id).await?.len() as i64 + 1;
        if newly_resolved {
            self.append_scoped_approval_resolved_event(
                &resolved,
                &task,
                &mut next_sequence_no,
                input.note.clone(),
            )
            .await?;
        }
        let mut policy_tool_action = None;
        if is_policy_tool {
            if let Some(binding) = &policy_binding {
                if decision == ApprovalDecision::Deny {
                    policy_tool_action = Some(
                        crate::app::policy_tool_approval_handoff::policy_tool_action(
                            &resolved, binding,
                        )?,
                    );
                }
            }
        }
        if is_policy_tool && decision == ApprovalDecision::Approve {
            if let Some(binding) = &policy_binding {
                crate::retrieval::admission::verify_policy_web_binding(
                    &resolved.tool_name,
                    &binding.input_json,
                    binding.web_binding_json.as_deref(),
                    now,
                )?;
            }
            anyhow::ensure!(
                selected_scope == zen_agent_domain::ApprovalScope::Once,
                "approval.policy_tool.once_required"
            );
            if resolved.state == zen_agent_domain::ApprovalRequestLifecycle::Approved {
                let handoff = self
                    .deps
                    .policy_tool_approvals
                    .as_ref()
                    .ok_or_else(|| anyhow!("approval.policy_tool.authority_unavailable"))?;
                let outcome = handoff
                    .consume_for_actor(
                        trusted_actor.clone(),
                        &resolved.request_id,
                        resolved.updated_at,
                        now,
                    )
                    .await?;
                match outcome {
                    ConsumePolicyToolOutcome::Consumed(binding) => {
                        policy_tool_action = Some(
                            crate::app::policy_tool_approval_handoff::policy_tool_action(
                                &resolved, &binding,
                            )?,
                        );
                    }
                    ConsumePolicyToolOutcome::AlreadyConsumed => {
                        bail!("approval.request.conflict")
                    }
                    ConsumePolicyToolOutcome::Expired => bail!("approval.request.expired"),
                    ConsumePolicyToolOutcome::Rejected { reason_code } => bail!(reason_code),
                }
            } else if resolved.state == zen_agent_domain::ApprovalRequestLifecycle::Consumed {
                bail!("approval.request.conflict");
            }
        }
        let projection = scoped_compatibility_projection(&resolved);
        let is_brokered_output =
            resolved.tool_name == crate::sandbox_execution::BROKERED_OUTPUT_TOOL_NAME;
        // Explicit prompts consume Once (no replay input) then complete the task
        // confirmation; they never dispatch a tool or resume a sandbox process.
        let mut prompt_consumed = false;
        if is_prompt {
            match decision {
                ApprovalDecision::Approve => {
                    anyhow::ensure!(
                        selected_scope == zen_agent_domain::ApprovalScope::Once,
                        "approval.prompt.once_required"
                    );
                    if resolved.state == zen_agent_domain::ApprovalRequestLifecycle::Approved {
                        match scoped
                            .consume_prompt(
                                trusted_actor.clone(),
                                &resolved.request_id,
                                resolved.updated_at,
                                now,
                            )
                            .await?
                        {
                            zen_agent_ports::ConsumePromptOutcome::Consumed => {
                                prompt_consumed = true;
                            }
                            zen_agent_ports::ConsumePromptOutcome::AlreadyConsumed => {
                                bail!("approval.request.conflict")
                            }
                            zen_agent_ports::ConsumePromptOutcome::Expired => {
                                bail!("approval.request.expired")
                            }
                            zen_agent_ports::ConsumePromptOutcome::Rejected { reason_code } => {
                                bail!(reason_code)
                            }
                        }
                    } else if resolved.state == zen_agent_domain::ApprovalRequestLifecycle::Consumed
                    {
                        prompt_consumed = true;
                    }
                }
                ApprovalDecision::Deny => {}
            }
        }
        let scoped_process_continuation =
            if is_policy_tool || is_brokered_output || is_document || is_prompt {
                None
            } else if resolved.state == zen_agent_domain::ApprovalRequestLifecycle::Approved {
                Some(
                    scoped
                        .resume_registered(&resolved.request_id.to_string(), now)
                        .await?,
                )
            } else {
                scoped.discard_registered(&resolved.request_id.to_string())?;
                None
            };
        let requested_action = if is_prompt {
            // The scoped record identifies the request as `approval.prompt`;
            // surface the human-facing action text the operator confirmed.
            crate::task::workflow::approvals::parse_approval_prompt(&task.input_text)
                .unwrap_or(projection.requested_action.clone())
        } else {
            projection.requested_action.clone()
        };
        Ok(ApprovalResponseResolution {
            document_export: is_document,
            turn_context: if is_document { None } else { turn_context },
            approval_request_id: resolved.request_id.to_string(),
            tool_call_id: resolved.tool_call_id,
            request_id: input.request_id.unwrap_or_default(),
            approval_source,
            approval_state: if (is_policy_tool || is_brokered_output || is_document)
                && resolved.state == zen_agent_domain::ApprovalRequestLifecycle::Consumed
                || (is_prompt && prompt_consumed)
            {
                "APPROVED".to_owned()
            } else {
                scoped_lifecycle_label(resolved.state).to_owned()
            },
            effective_scope: selected_scope,
            task,
            session_id,
            requested_action,
            resolution_note: resolved.decision_note.unwrap_or_default(),
            policy_tool_action,
            scoped_process_continuation,
            scoped_output_request_id: is_brokered_output.then_some(resolved.request_id),
            next_sequence_no,
        })
    }

    async fn append_scoped_approval_resolved_event(
        &self,
        approval: &ScopedApprovalRequestRecord,
        task: &TaskRecord,
        next_sequence_no: &mut i64,
        note: String,
    ) -> Result<()> {
        self.deps
            .journal
            .append(
                &approval.session_id,
                next_sequence_no,
                RuntimeEventKind::ApprovalResolved,
                serde_json::to_string(&ApprovalResolvedPayload {
                    approval_request_id: approval.request_id.to_string(),
                    task_id: task.task_id.0.to_string(),
                    session_id: approval.session_id.0.to_string(),
                    turn_id: approval.turn_id.clone(),
                    tool_call_id: approval.tool_call_id.clone(),
                    approval_state: scoped_lifecycle_label(approval.state).to_owned(),
                    expires_at: Some(
                        approval
                            .expires_at
                            .format(&time::format_description::well_known::Rfc3339)?,
                    ),
                    decision: scoped_lifecycle_label(approval.state).to_owned(),
                    note,
                })?,
            )
            .await?;
        *next_sequence_no += 1;
        Ok(())
    }

    fn approval_resolution_from_record(
        &self,
        approval: ApprovalRequestRecord,
        task: TaskRecord,
        next_sequence_no: i64,
        request_id: String,
        turn_context: Option<crate::session::cancellation::TurnExecutionContext>,
    ) -> Result<ApprovalResponseResolution> {
        anyhow::ensure!(
            approval.approval_state == ApprovalRequestState::Denied,
            "approval.legacy_authority_read_only_v0200"
        );
        let policy_tool_action = parse_policy_tool_approval_action(&approval.requested_action)?
            .map(|action| ApprovalPolicyToolAction {
                tool_name: action.tool_name,
                input_json: action.input_json,
                estimated_tool_units: action.estimated_tool_units,
                sandbox_profile_name: action.sandbox_profile_name,
                completion_mode: action.completion_mode,
                provider_tool_call_id: action.provider_tool_call_id,
                web_approval_binding: action.web_approval_binding,
                mcp_approval_binding_digest: action.mcp_approval_binding_digest,
            });
        Ok(ApprovalResponseResolution {
            document_export: false,
            turn_context,
            approval_request_id: approval.approval_request_id.0.to_string(),
            tool_call_id: approval.tool_call_id,
            request_id,
            approval_source: approval.source,
            approval_state: approval.approval_state.as_str().to_owned(),
            effective_scope: zen_agent_domain::ApprovalScope::Once,
            session_id: approval.session_id,
            requested_action: approval.requested_action,
            resolution_note: approval.resolution_note.unwrap_or_default(),
            policy_tool_action,
            scoped_process_continuation: None,
            scoped_output_request_id: None,
            next_sequence_no,
            task,
        })
    }

    async fn append_approval_resolved_event(
        &self,
        approval: &ApprovalRequestRecord,
        task: &TaskRecord,
        next_sequence_no: &mut i64,
        note: String,
    ) -> Result<()> {
        self.deps
            .journal
            .append(
                &approval.session_id,
                next_sequence_no,
                RuntimeEventKind::ApprovalResolved,
                serde_json::to_string(&ApprovalResolvedPayload {
                    approval_request_id: approval.approval_request_id.0.to_string(),
                    task_id: task.task_id.0.to_string(),
                    session_id: approval.session_id.0.to_string(),
                    turn_id: task.turn_id.clone(),
                    tool_call_id: approval.tool_call_id.clone(),
                    approval_state: approval.approval_state.as_str().to_owned(),
                    expires_at: approval.expires_at.and_then(|value| {
                        value
                            .format(&time::format_description::well_known::Rfc3339)
                            .ok()
                    }),
                    decision: approval.approval_state.as_str().to_owned(),
                    note,
                })?,
            )
            .await?;
        Ok(())
    }

    pub(crate) async fn expire_pending_approvals(
        &self,
        input: ExpirePendingApprovalsInput,
    ) -> Result<ApprovalExpirySweepResult> {
        validate_approval_expiry_limit(input.limit)?;
        let mut result = ApprovalExpirySweepResult::default();
        if let Some(scoped) = &self.deps.scoped_approvals {
            scoped
                .expire_readonly_git_views(input.now, input.limit)
                .await?;
            // Policy-tool and explicit-prompt Once requests share one sweep so
            // an expired request can never linger in PENDING/APPROVED and be
            // consumed later. Process/output/document keep their own paths.
            for request in scoped
                .list_expired_once_requests(input.limit, input.now)
                .await?
            {
                if request.tool_name == crate::sandbox_execution::BROKERED_OUTPUT_TOOL_NAME
                    || request.tool_name == "document.export"
                {
                    continue;
                }
                match scoped.expire_once_request(&request, input.now).await {
                    Ok(true) => result.expired_count += 1,
                    // AlreadyExpired/Conflict: still try to settle the task below
                    // so a prior partial sweep cannot strand it in WAITING_APPROVAL.
                    Ok(false) => {}
                    Err(_) => {
                        result.failed_count += 1;
                        continue;
                    }
                }
                // Finalize is idempotent (guarded by the ApprovalResolved scan),
                // so it is safe to attempt even when the transition was no-op.
                match self
                    .finalize_expired_once_request(&request, input.now)
                    .await
                {
                    Ok(true) => result.completed_count += 1,
                    Ok(false) => {}
                    Err(_) => result.failed_count += 1,
                }
            }
            // Pick up requests that a prior sweep already moved to EXPIRED but
            // whose task it never settled (crash between transition and finalize).
            for request in scoped
                .list_expired_once_needing_finalization(input.limit)
                .await?
            {
                match self
                    .finalize_expired_once_request(&request, input.now)
                    .await
                {
                    Ok(true) => result.completed_count += 1,
                    Ok(false) => {}
                    Err(_) => result.failed_count += 1,
                }
            }
        }
        if let Some(scoped) = &self.deps.scoped_approvals {
            for request in scoped
                .list_expired_pending_output_requests(input.limit, input.now)
                .await?
            {
                let expired = match scoped
                    .expire_pending_output_request(&request, input.now)
                    .await
                {
                    Ok(expired) => expired,
                    Err(_) => {
                        result.failed_count += 1;
                        continue;
                    }
                };
                if expired {
                    result.expired_count += 1;
                }
                match self.finalize_expired_output_request(&request).await {
                    Ok(completed) => {
                        if scoped
                            .retire_expired_output_binding(&request.request_id)
                            .await
                            .is_err()
                        {
                            result.failed_count += 1;
                        } else if completed {
                            result.completed_count += 1;
                        }
                    }
                    Err(_) => result.failed_count += 1,
                }
            }
        }
        Ok(result)
    }

    /// Close out a task still waiting on an expired Once prompt/policy request.
    /// The request is already EXPIRED; this only reconciles the task and emits
    /// one ApprovalResolved event, never re-dispatching or restoring authority.
    async fn finalize_expired_once_request(
        &self,
        request: &ScopedApprovalRequestRecord,
        now: OffsetDateTime,
    ) -> Result<bool> {
        let Some(task) = self.deps.tasks.get_task(&request.task_id).await? else {
            return Ok(false);
        };
        if task.lifecycle_state != TaskLifecycleState::WaitingApproval {
            return Ok(false);
        }
        let events = self.deps.journal.list(&request.session_id).await?;
        let mut next_sequence_no = events
            .iter()
            .map(|event| event.sequence_no)
            .max()
            .unwrap_or(0)
            + 1;
        let already_recorded = events.iter().any(|event| {
            event.event_kind == RuntimeEventKind::ApprovalResolved
                && serde_json::from_str::<ApprovalResolvedPayload>(&event.payload_json).is_ok_and(
                    |payload| payload.approval_request_id == request.request_id.to_string(),
                )
        });
        if !already_recorded {
            let mut expired = request.clone();
            expired.state = zen_agent_domain::ApprovalRequestLifecycle::Expired;
            self.append_scoped_approval_resolved_event(
                &expired,
                &task,
                &mut next_sequence_no,
                "approval_expired_fail_closed".to_owned(),
            )
            .await?;
        }
        // Policy-tool requests emitted a ToolCallRequested when admitted. Close
        // it with a terminal Denied outcome so the journal has no dangling call;
        // the binding is only used to build the display action, never to execute.
        let policy_tool_action = match self.deps.policy_tool_approvals.as_ref() {
            Some(handoff) => match handoff.get_binding(&request.request_id).await? {
                Some(binding) => Some(
                    crate::app::policy_tool_approval_handoff::policy_tool_action(
                        request, &binding,
                    )?,
                ),
                None => None,
            },
            None => None,
        };
        let resolution = ApprovalResponseResolution {
            document_export: false,
            turn_context: None,
            approval_request_id: request.request_id.to_string(),
            tool_call_id: request.tool_call_id.clone(),
            request_id: String::new(),
            approval_source: zen_agent_domain::ApprovalSource::ExistingClient,
            approval_state: "DENIED".to_owned(),
            effective_scope: zen_agent_domain::ApprovalScope::Once,
            task,
            session_id: request.session_id.clone(),
            requested_action: scoped_compatibility_projection(request).requested_action,
            resolution_note: "approval_expired_fail_closed".to_owned(),
            policy_tool_action,
            scoped_process_continuation: None,
            scoped_output_request_id: None,
            next_sequence_no,
        };
        let _ = now;
        self.complete_approval_denied(resolution).await?;
        Ok(true)
    }

    async fn finalize_expired_output_request(
        &self,
        request: &ScopedApprovalRequestRecord,
    ) -> Result<bool> {
        let task = self
            .deps
            .tasks
            .get_task(&request.task_id)
            .await?
            .ok_or_else(|| anyhow!("approval.output.task_missing"))?;
        if matches!(
            task.lifecycle_state,
            TaskLifecycleState::Canceled
                | TaskLifecycleState::Completed
                | TaskLifecycleState::Failed
        ) {
            self.discard_brokered_output_candidate(&request.request_id)
                .await?;
            return Ok(false);
        }
        anyhow::ensure!(
            task.lifecycle_state == TaskLifecycleState::WaitingApproval,
            "approval.output.expiry_task_state_invalid"
        );
        let events = self.deps.journal.list(&request.session_id).await?;
        let mut next_sequence_no = events.len() as i64 + 1;
        let already_resolved = events.iter().any(|event| {
            event.event_kind == RuntimeEventKind::ApprovalResolved
                && serde_json::from_str::<ApprovalResolvedPayload>(&event.payload_json).is_ok_and(
                    |payload| payload.approval_request_id == request.request_id.to_string(),
                )
        });
        if !already_resolved {
            let mut expired = request.clone();
            expired.state = zen_agent_domain::ApprovalRequestLifecycle::Expired;
            self.append_scoped_approval_resolved_event(
                &expired,
                &task,
                &mut next_sequence_no,
                "approval_expired_fail_closed".to_owned(),
            )
            .await?;
        }
        self.discard_brokered_output_candidate(&request.request_id)
            .await?;
        let resolution = ApprovalResponseResolution {
            document_export: false,
            turn_context: None,
            approval_request_id: request.request_id.to_string(),
            tool_call_id: request.tool_call_id.clone(),
            request_id: String::new(),
            approval_source: zen_agent_domain::ApprovalSource::ExistingClient,
            approval_state: "DENIED".to_owned(),
            effective_scope: zen_agent_domain::ApprovalScope::Once,
            task,
            session_id: request.session_id.clone(),
            requested_action: scoped_compatibility_projection(request).requested_action,
            resolution_note: "approval_expired_fail_closed".to_owned(),
            policy_tool_action: None,
            scoped_process_continuation: None,
            scoped_output_request_id: Some(request.request_id.clone()),
            next_sequence_no,
        };
        self.complete_approval_denied(resolution).await?;
        Ok(true)
    }

    pub(crate) async fn reconcile_fail_closed_approvals(
        &self,
        input: ExpirePendingApprovalsInput,
    ) -> Result<ApprovalExpirySweepResult> {
        validate_approval_expiry_limit(input.limit)?;
        let mut result = self.expire_pending_approvals(input).await?;
        let denied = self
            .deps
            .approvals
            .list_fail_closed_denied_approvals_needing_completion(input.limit)
            .await?;
        for approval in denied {
            match self.finalize_fail_closed_denial(approval).await {
                Ok(true) => result.completed_count += 1,
                Ok(false) => {}
                Err(_) => result.failed_count += 1,
            }
        }
        // Legacy approvals deauthorized by migration are already DENIED; only
        // terminate their still-waiting task so it never lingers in
        // WAITING_APPROVAL. The approval row itself is left untouched.
        let legacy_inactive = self
            .deps
            .approvals
            .list_legacy_inactive_denied_approvals_needing_completion(input.limit)
            .await?;
        for approval in legacy_inactive {
            match self.finalize_legacy_inactive_denial(approval).await {
                Ok(true) => result.completed_count += 1,
                Ok(false) => {}
                Err(_) => result.failed_count += 1,
            }
        }
        Ok(result)
    }

    /// Terminate a task still waiting on a migrated-away legacy approval. The
    /// approval stays DENIED/`v0200_legacy_inactive`; a user must explicitly
    /// retry to obtain a fresh Once request.
    async fn finalize_legacy_inactive_denial(
        &self,
        approval: ApprovalRequestRecord,
    ) -> Result<bool> {
        let Some(task) = self.deps.tasks.get_task(&approval.task_id).await? else {
            return Ok(false);
        };
        if task.lifecycle_state != TaskLifecycleState::WaitingApproval {
            return Ok(false);
        }
        let events = self.deps.journal.list(&approval.session_id).await?;
        let mut next_sequence_no = events
            .iter()
            .map(|event| event.sequence_no)
            .max()
            .unwrap_or(0)
            + 1;
        let already_recorded = events.iter().any(|event| {
            event.event_kind == RuntimeEventKind::ApprovalResolved
                && serde_json::from_str::<ApprovalResolvedPayload>(&event.payload_json).is_ok_and(
                    |payload| {
                        payload.approval_request_id == approval.approval_request_id.0.to_string()
                    },
                )
        });
        if !already_recorded {
            self.append_approval_resolved_event(
                &approval,
                &task,
                &mut next_sequence_no,
                "v0200_legacy_inactive".to_owned(),
            )
            .await?;
        }
        let resolution = self.approval_resolution_from_record(
            approval,
            task,
            next_sequence_no,
            String::new(),
            None,
        )?;
        self.complete_approval_denied(resolution).await?;
        Ok(true)
    }

    async fn finalize_fail_closed_denial(&self, approval: ApprovalRequestRecord) -> Result<bool> {
        let task = self
            .deps
            .tasks
            .get_task(&approval.task_id)
            .await?
            .ok_or_else(|| anyhow!("task not found for fail-closed approval"))?;
        if task.lifecycle_state != TaskLifecycleState::WaitingApproval {
            return Ok(false);
        }
        let events = self.deps.journal.list(&approval.session_id).await?;
        let already_recorded = events.iter().any(|event| {
            event.event_kind == RuntimeEventKind::ApprovalResolved
                && serde_json::from_str::<ApprovalResolvedPayload>(&event.payload_json)
                    .map(|payload| {
                        payload.approval_request_id == approval.approval_request_id.0.to_string()
                    })
                    .unwrap_or(false)
        });
        let mut next_sequence_no = events
            .iter()
            .map(|event| event.sequence_no)
            .max()
            .unwrap_or(0)
            + 1;
        if !already_recorded {
            self.append_approval_resolved_event(
                &approval,
                &task,
                &mut next_sequence_no,
                approval
                    .resolution_note
                    .clone()
                    .unwrap_or_else(|| "approval_expired_fail_closed".to_owned()),
            )
            .await?;
        }
        let resolution = self.approval_resolution_from_record(
            approval,
            task,
            next_sequence_no,
            String::new(),
            None,
        )?;
        self.complete_approval_denied(resolution).await?;
        Ok(true)
    }

    pub(crate) async fn complete_resolved_approval_without_tool_continuation(
        &self,
        resolution: ApprovalResponseResolution,
    ) -> Result<TaskRecord> {
        if resolution.document_export {
            return Ok(resolution.task);
        }
        if let Some(request_id) = resolution.scoped_output_request_id.clone() {
            return match resolution.approval_state.as_str() {
                "APPROVED" => Err(anyhow!("approval.output.requires_tool_continuation")),
                "DENIED" => {
                    self.discard_brokered_output_candidate(&request_id).await?;
                    self.complete_approval_denied(resolution).await
                }
                _ => Err(anyhow!("approval.output.authority_unavailable")),
            };
        }
        match resolution.approval_state.as_str() {
            "APPROVED" if resolution.policy_tool_action.is_none() => {
                self.complete_non_tool_approval_approved(resolution).await
            }
            "APPROVED" => Err(anyhow!(
                "approved policy tool approval requires tool continuation"
            )),
            "DENIED" => self.complete_approval_denied(resolution).await,
            _ => Err(anyhow!("unsupported approval resolution state")),
        }
    }

    async fn discard_brokered_output_candidate(
        &self,
        request_id: &zen_agent_domain::ScopedApprovalRequestId,
    ) -> Result<()> {
        let scoped = self
            .deps
            .scoped_approvals
            .as_ref()
            .ok_or_else(|| anyhow!("approval.scoped_authority_unavailable"))?;
        let bridge = self
            .deps
            .sandbox_process_bridge
            .as_ref()
            .ok_or_else(|| anyhow!("sandbox.output_broker_unavailable"))?;
        let binding = scoped.get_pending_output_binding(request_id).await?;
        bridge
            .discard_brokered_output_candidate(binding.candidate())
            .await
    }

    pub(crate) async fn continue_approved_brokered_output(
        &self,
        request_id: &zen_agent_domain::ScopedApprovalRequestId,
        resolution: ApprovalResponseResolution,
    ) -> Result<ApprovedOutputContinuation> {
        let scoped = self
            .deps
            .scoped_approvals
            .as_ref()
            .ok_or_else(|| anyhow!("approval.scoped_authority_unavailable"))?;
        let bridge = self
            .deps
            .sandbox_process_bridge
            .as_ref()
            .ok_or_else(|| anyhow!("sandbox.output_broker_unavailable"))?;
        let record = scoped
            .get_scoped_request(&request_id.to_string())
            .await?
            .ok_or_else(|| anyhow!("approval.output.request_missing"))?;
        let binding = scoped.get_pending_output_binding(request_id).await?;
        binding.validate_request(&record)?;
        anyhow::ensure!(
            binding.task_id() == &resolution.task.task_id
                && binding.session_id() == &resolution.session_id,
            "approval.output.task_binding_mismatch"
        );
        let session = self
            .deps
            .sessions
            .get_session(&resolution.session_id)
            .await?
            .ok_or_else(|| anyhow!("approval.output.session_missing"))?;
        anyhow::ensure!(
            session.workspace_id == binding.workspace_id()
                && same_output_workspace_root(
                    &session.authorization_root,
                    binding.workspace_root()
                ),
            "approval.output.workspace_binding_mismatch"
        );
        let restriction = self
            .deps
            .sessions
            .session_authority_restriction(&resolution.session_id)
            .await?;
        let ingress =
            crate::session::api::TrustedIngressContext::from_session_restriction(restriction);
        anyhow::ensure!(
            ingress.origin() == Some(record.origin),
            "approval.output.origin_mismatch"
        );
        let effect_already_succeeded = scoped.brokered_output_apply_succeeded(&record).await?;
        if !effect_already_succeeded {
            let now = OffsetDateTime::now_utc();
            let expected_breaker_epoch = scoped.current_breaker_epoch().await?;
            let prepared = bridge
                .prepare_brokered_output_approval(
                    binding.candidate().clone(),
                    crate::sandbox_execution::BrokeredOutputApprovalContext {
                        workspace_id: binding.workspace_id().to_owned(),
                        workspace_root: binding.workspace_root().to_path_buf(),
                        session_id: resolution.session_id.0.to_string(),
                        task_id: resolution.task.task_id.0.to_string(),
                        origin: record.origin,
                        ttl_policy: scoped.ttl_policy().clone(),
                        expected_breaker_epoch,
                        cancellation: resolution
                            .turn_context
                            .as_ref()
                            .map(
                                crate::session::cancellation::TurnExecutionContext::cancellation_token,
                            )
                            .unwrap_or_default(),
                        now,
                    },
                )
                .await
                .map_err(anyhow::Error::from)?;
            let mut request = scoped
                .resume_brokered_output(&record, prepared, now)
                .await?;
            request.trusted_actor = resolution
                .turn_context
                .as_ref()
                .and_then(|context| context.actor())
                .cloned();
            self.deps
                .sessions
                .authorize_execution(&resolution.task, request.trusted_actor.as_ref())
                .await?;
            bridge
                .apply_brokered_output(request)
                .await
                .map_err(anyhow::Error::from)?;
        }
        let call = if effect_already_succeeded {
            let existing = self
                .deps
                .tool_calls
                .get_tool_call(binding.process_tool_call_id())
                .await?
                .ok_or_else(|| anyhow!("approval.output.process_call_missing"))?;
            anyhow::ensure!(
                existing.task_id == *binding.task_id()
                    && existing.session_id == *binding.session_id()
                    && existing.tool_name == "constrained.snapshot.test"
                    && existing.output_json.is_some(),
                "approval.output.process_call_mismatch"
            );
            match existing.lifecycle_state {
                ToolCallLifecycleState::Running => {
                    finish_bound_output_process_call(self.deps.tool_calls.as_ref(), &binding)
                        .await?
                }
                ToolCallLifecycleState::Succeeded => existing,
                _ => bail!("approval.output.process_call_mismatch"),
            }
        } else {
            finish_bound_output_process_call(self.deps.tool_calls.as_ref(), &binding).await?
        };
        let output_json = call
            .output_json
            .clone()
            .ok_or_else(|| anyhow!("approval.output.process_result_missing"))?;
        let prior_events = self.deps.journal.list(&resolution.session_id).await?;
        let mut next_sequence_no = resolution
            .next_sequence_no
            .max(prior_events.len() as i64 + 1);
        let completed = prior_events
            .iter()
            .filter(|event| event.event_kind == RuntimeEventKind::ToolCallCompleted)
            .filter_map(|event| {
                serde_json::from_str::<ToolCallCompletedPayload>(&event.payload_json).ok()
            })
            .filter(|payload| payload.tool_call_id == call.tool_call_id.0.to_string())
            .collect::<Vec<_>>();
        anyhow::ensure!(
            completed.len() <= 1,
            "approval.output.process_event_duplicate"
        );
        if let Some(existing) = completed.first() {
            anyhow::ensure!(
                existing.task_id == resolution.task.task_id.0.to_string()
                    && existing.turn_id == resolution.task.turn_id
                    && existing.tool_name == call.tool_name
                    && existing.outcome == ToolCallLifecycleState::Succeeded.as_str()
                    && existing.output_json == output_json,
                "approval.output.process_event_mismatch"
            );
        } else {
            self.deps
                .journal
                .append(
                    &resolution.session_id,
                    &mut next_sequence_no,
                    RuntimeEventKind::ToolCallCompleted,
                    serde_json::to_string(&ToolCallCompletedPayload {
                        tool_call_id: call.tool_call_id.0.to_string(),
                        task_id: resolution.task.task_id.0.to_string(),
                        turn_id: resolution.task.turn_id.clone(),
                        tool_name: call.tool_name.clone(),
                        outcome: call.lifecycle_state.as_str().to_owned(),
                        output_projection_json: Some(tool_event_output_projection(&output_json)),
                        output_json: output_json.clone(),
                    })?,
                )
                .await?;
        }
        let planned = if resolution.task.lifecycle_state == TaskLifecycleState::Planned {
            anyhow::ensure!(
                effect_already_succeeded,
                "approval.output.planned_without_succeeded_effect"
            );
            let planned_runtime = prior_events
                .iter()
                .filter(|event| event.event_kind == RuntimeEventKind::TaskStateChanged)
                .filter_map(|event| {
                    serde_json::from_str::<TaskStateChangedPayload>(&event.payload_json).ok()
                })
                .filter(|payload| {
                    payload.task_id == resolution.task.task_id.0.to_string()
                        && payload.to_state == TaskLifecycleState::Planned.as_str()
                })
                .collect::<Vec<_>>();
            let matching_runtime = planned_runtime
                .iter()
                .filter(|payload| {
                    payload.from_state == TaskLifecycleState::WaitingApproval.as_str()
                        && payload.reason == "brokered output approved"
                })
                .count();
            let task_events = self
                .deps
                .task_events
                .list_task_events(&resolution.task.task_id)
                .await?;
            let planned_task_events = task_events
                .iter()
                .filter(|event| event.event_kind == TaskEventKind::TaskTransitioned)
                .filter_map(|event| {
                    serde_json::from_str::<TaskTransitionedPayload>(&event.payload_json).ok()
                })
                .filter(|payload| payload.to_state == TaskLifecycleState::Planned.as_str())
                .collect::<Vec<_>>();
            let matching_task = planned_task_events
                .iter()
                .filter(|payload| {
                    payload.from_state == TaskLifecycleState::WaitingApproval.as_str()
                        && payload.reason == "brokered output approved"
                })
                .count();
            anyhow::ensure!(
                planned_runtime.len() == matching_runtime
                    && matching_runtime <= 1
                    && planned_task_events.len() == matching_task
                    && matching_task <= 1,
                "approval.output.planned_transition_mismatch"
            );
            if matching_task == 0 {
                self.deps
                    .task_events
                    .append_task_event(TaskEventRecord {
                        event_id: TaskEventId(Uuid::new_v4()),
                        task_id: resolution.task.task_id.clone(),
                        sequence_no: task_events.len() as i64 + 1,
                        event_kind: TaskEventKind::TaskTransitioned,
                        payload_json: serde_json::to_string(&TaskTransitionedPayload {
                            from_state: TaskLifecycleState::WaitingApproval.as_str().to_owned(),
                            to_state: TaskLifecycleState::Planned.as_str().to_owned(),
                            reason: "brokered output approved".to_owned(),
                        })?,
                        recorded_at: OffsetDateTime::now_utc(),
                    })
                    .await?;
            }
            if matching_runtime == 0 {
                self.deps
                    .journal
                    .append(
                        &resolution.session_id,
                        &mut next_sequence_no,
                        RuntimeEventKind::TaskStateChanged,
                        serde_json::to_string(&TaskStateChangedPayload {
                            task_id: resolution.task.task_id.0.to_string(),
                            from_state: TaskLifecycleState::WaitingApproval.as_str().to_owned(),
                            to_state: TaskLifecycleState::Planned.as_str().to_owned(),
                            reason: "brokered output approved".to_owned(),
                        })?,
                    )
                    .await?;
            }
            resolution.task
        } else {
            self.transition_record_and_runtime_event(
                &resolution.session_id,
                resolution.task,
                TaskLifecycleState::Planned,
                "brokered output approved",
                &mut next_sequence_no,
            )
            .await?
        };
        let executing = self
            .transition_record_and_runtime_event(
                &resolution.session_id,
                planned,
                TaskLifecycleState::Executing,
                "resuming after brokered output",
                &mut next_sequence_no,
            )
            .await?;
        Ok(ApprovedOutputContinuation {
            outcome: RegisteredToolExecutionOutcome {
                task: executing,
                tool_result_message: zen_agent_domain::ModelMessage::tool(
                    binding
                        .provider_tool_call_id()
                        .map(str::to_owned)
                        .unwrap_or_else(|| call.tool_call_id.0.to_string()),
                    Some(call.tool_name),
                    output_json,
                ),
                next_sequence_no,
                pending_task_transitions: Vec::new(),
                recommended_task_transition: None,
                is_unknown_or_invisible_reject: false,
            },
            completion_mode: binding.completion_mode().to_owned(),
        })
    }

    pub(crate) async fn prepare_approved_tool_continuation(
        &self,
        resolution: ApprovalResponseResolution,
    ) -> Result<ApprovedToolContinuationPreparation> {
        if resolution.approval_state != "APPROVED" {
            return Err(anyhow!("approval response is not approved"));
        }
        if resolution.policy_tool_action.is_none()
            && resolution.scoped_process_continuation.is_none()
        {
            return Err(anyhow!(
                "approved response does not require tool continuation"
            ));
        }

        self.deps
            .sessions
            .authorize_execution(
                &resolution.task,
                resolution
                    .turn_context
                    .as_ref()
                    .and_then(|context| context.actor()),
            )
            .await?;

        let mut next_sequence_no = resolution.next_sequence_no;
        let planned = self
            .transition_record_and_runtime_event(
                &resolution.session_id,
                resolution.task,
                TaskLifecycleState::Planned,
                "approval granted",
                &mut next_sequence_no,
            )
            .await?;
        let executing = self
            .transition_record_and_runtime_event(
                &resolution.session_id,
                planned,
                TaskLifecycleState::Executing,
                "resuming after approval",
                &mut next_sequence_no,
            )
            .await?;

        Ok(ApprovedToolContinuationPreparation {
            task: executing,
            next_sequence_no,
        })
    }

    async fn complete_non_tool_approval_approved(
        &self,
        resolution: ApprovalResponseResolution,
    ) -> Result<TaskRecord> {
        let mut next_sequence_no = resolution.next_sequence_no;
        let planned = self
            .transition_record_and_runtime_event(
                &resolution.session_id,
                resolution.task,
                TaskLifecycleState::Planned,
                "approval granted",
                &mut next_sequence_no,
            )
            .await?;
        let executing = self
            .transition_record_and_runtime_event(
                &resolution.session_id,
                planned,
                TaskLifecycleState::Executing,
                "resuming after approval",
                &mut next_sequence_no,
            )
            .await?;
        self.deps
            .journal
            .append(
                &resolution.session_id,
                &mut next_sequence_no,
                RuntimeEventKind::AssistantTurnCompleted,
                serde_json::to_string(&AssistantTurnCompletedPayload {
                    task_id: executing.task_id.0.to_string(),
                    turn_id: String::new(),
                    assistant_text: format!(
                        "stub-approval-approved: {}",
                        resolution.requested_action
                    ),
                })?,
            )
            .await?;
        self.transition_record_and_runtime_event(
            &resolution.session_id,
            executing,
            TaskLifecycleState::Completed,
            "approval resolution persisted",
            &mut next_sequence_no,
        )
        .await
    }

    async fn complete_approval_denied(
        &self,
        resolution: ApprovalResponseResolution,
    ) -> Result<TaskRecord> {
        if matches!(
            resolution.task.lifecycle_state,
            TaskLifecycleState::Canceled
                | TaskLifecycleState::Completed
                | TaskLifecycleState::Failed
        ) {
            return Ok(resolution.task);
        }
        let turn_context = resolution.turn_context.clone();
        if let Some(context) = &turn_context {
            if !context
                .try_claim_terminal(crate::session::cancellation::TurnTerminalOutcome::Refused)
            {
                return Err(anyhow!("turn.terminal_lost"));
            }
        }
        let result = self.complete_claimed_approval_denied(resolution).await;
        match result {
            Ok((task, last_sequence)) => {
                if let Some(context) = turn_context {
                    context.persist_terminal(last_sequence)?;
                }
                Ok(task)
            }
            Err(error) => {
                if let Some(context) = turn_context {
                    context.quarantine();
                }
                Err(error)
            }
        }
    }

    async fn complete_claimed_approval_denied(
        &self,
        resolution: ApprovalResponseResolution,
    ) -> Result<(TaskRecord, u64)> {
        let mut next_sequence_no = resolution.next_sequence_no;
        if let Some(request_id) = resolution.scoped_output_request_id.as_ref() {
            let scoped = self
                .deps
                .scoped_approvals
                .as_ref()
                .ok_or_else(|| anyhow!("approval.scoped_authority_unavailable"))?;
            let binding = scoped.get_pending_output_binding(request_id).await?;
            let call =
                fail_bound_output_process_call(self.deps.tool_calls.as_ref(), &binding).await?;
            let output_json = call
                .output_json
                .clone()
                .ok_or_else(|| anyhow!("approval.output.process_result_missing"))?;
            let already_completed = self
                .deps
                .journal
                .list(&resolution.session_id)
                .await?
                .iter()
                .any(|event| {
                    event.event_kind == RuntimeEventKind::ToolCallCompleted
                        && serde_json::from_str::<ToolCallCompletedPayload>(&event.payload_json)
                            .is_ok_and(|payload| {
                                payload.tool_call_id == call.tool_call_id.0.to_string()
                            })
                });
            if !already_completed {
                self.deps
                    .journal
                    .append(
                        &resolution.session_id,
                        &mut next_sequence_no,
                        RuntimeEventKind::ToolCallCompleted,
                        serde_json::to_string(&ToolCallCompletedPayload {
                            tool_call_id: call.tool_call_id.0.to_string(),
                            task_id: resolution.task.task_id.0.to_string(),
                            turn_id: resolution.task.turn_id.clone(),
                            tool_name: call.tool_name,
                            outcome: call.lifecycle_state.as_str().to_owned(),
                            output_projection_json: Some(tool_event_output_projection(
                                &output_json,
                            )),
                            output_json,
                        })?,
                    )
                    .await?;
            }
        }
        if let Some(action) = resolution.policy_tool_action {
            let output_json = tool_runtime_contract_output_json(
                ToolRuntimeContractKind::ApprovalDenied,
                "approval denied",
                "approval denied; tool not executed",
                resolution.resolution_note.clone(),
                true,
            );
            let output_projection_json = Some(tool_event_output_projection(&output_json));
            self.deps
                .journal
                .append(
                    &resolution.session_id,
                    &mut next_sequence_no,
                    RuntimeEventKind::ToolCallCompleted,
                    serde_json::to_string(&ToolCallCompletedPayload {
                        tool_call_id: resolution.tool_call_id.clone(),
                        task_id: resolution.task.task_id.0.to_string(),
                        turn_id: resolution.task.turn_id.clone(),
                        tool_name: action.tool_name,
                        outcome: ToolRuntimeOutcome::Denied.as_str().to_owned(),
                        output_json,
                        output_projection_json,
                    })?,
                )
                .await?;
        }
        self.deps
            .journal
            .append(
                &resolution.session_id,
                &mut next_sequence_no,
                RuntimeEventKind::AssistantTurnCompleted,
                serde_json::to_string(&AssistantTurnCompletedPayload {
                    task_id: resolution.task.task_id.0.to_string(),
                    turn_id: resolution.task.turn_id.clone(),
                    assistant_text: format!(
                        "stub-approval-denied: {}",
                        resolution.requested_action
                    ),
                })?,
            )
            .await?;
        let task = self
            .transition_record_and_runtime_event(
                &resolution.session_id,
                resolution.task,
                TaskLifecycleState::Canceled,
                "approval denied",
                &mut next_sequence_no,
            )
            .await?;
        Ok((task, (next_sequence_no - 1) as u64))
    }

    pub(crate) async fn get_background_job(
        &self,
        background_job_id: String,
    ) -> Result<Option<BackgroundJobSnapshot>> {
        let background_job_id = BackgroundJobId(Uuid::parse_str(&background_job_id)?);
        let job = self
            .deps
            .background_jobs
            .get_background_job(&background_job_id)
            .await?;
        job.as_ref().map(build_background_job_snapshot).transpose()
    }

    pub(crate) async fn list_task_background_jobs(
        &self,
        task_id: String,
    ) -> Result<Vec<BackgroundJobSnapshot>> {
        let task_id = TaskId(Uuid::parse_str(&task_id)?);
        self.deps
            .background_jobs
            .list_task_background_jobs(&task_id)
            .await?
            .into_iter()
            .map(|job| build_background_job_snapshot(&job))
            .collect()
    }

    pub(crate) async fn run_due_background_jobs_once(
        &self,
        now: OffsetDateTime,
    ) -> Result<SchedulerTickResult> {
        let runtime = SchedulerRuntimeConfig::manual_background_defaults();
        let summary = self
            .run_configured_background_jobs_once(
                &format!("{}:background-job", runtime.holder_id),
                &runtime.background_jobs,
                &runtime.retry,
                now,
            )
            .await?;
        Ok(SchedulerTickResult {
            executed_job_count: summary.executed_count,
            failed_job_count: summary.failed_count,
            claimed_job_count: summary.claimed_count,
            retry_scheduled_count: summary.retry_scheduled_count,
            dead_lettered_count: summary.dead_lettered_count,
            recovery_required_count: summary.recovery_required_count,
            stale_fence_count: summary.stale_fence_count,
        })
    }

    pub(crate) async fn run_configured_background_jobs_once(
        &self,
        holder_id: &str,
        worker: &SchedulerWorkerConfig,
        retry: &SchedulerRetryConfig,
        now: OffsetDateTime,
    ) -> Result<SchedulerTickSummary> {
        if !worker.enabled {
            return Ok(SchedulerTickSummary::default());
        }
        let recovery = self
            .deps
            .background_jobs
            .recover_expired_background_jobs(BackgroundJobRecoveryRequest {
                now,
                limit: worker.batch_limit,
            })
            .await?;
        // Durable pending windows survive the gap between a page commit and job completion.
        // Rescan bounded metadata on each scheduler tick so a crash cannot strand a page.
        if self.deps.memory_deposition_policy.enabled
            && self.deps.memory_deposition_policy.archivist_mode
                == MemoryArchivistMode::Deterministic
        {
            let pending = self
                .deps
                .memory_deposition
                .list_pending_memory_archivist_progress(worker.batch_limit.min(100) as u32)
                .await?;
            for progress in pending {
                let trigger = if self.deps.memory_deposition_policy.preset
                    == MemoryArchivistPreset::Threshold
                {
                    "threshold"
                } else {
                    "background"
                };
                self.enqueue_threshold_memory_archivist(
                    &progress.session_id,
                    &progress.workspace_id,
                    now,
                    trigger,
                )
                .await?;
            }
        }
        let mut summary = SchedulerTickSummary {
            retry_scheduled_count: recovery.retry_scheduled_count,
            dead_lettered_count: recovery.dead_lettered_count,
            recovery_required_count: recovery.recovery_required_count,
            ..Default::default()
        };
        let mut remaining = worker.batch_limit;
        while remaining > 0 {
            let slice = remaining.min(worker.max_concurrency);
            let claims = self
                .deps
                .background_jobs
                .claim_due_background_jobs(BackgroundJobClaimRequest {
                    holder_id: holder_id.to_owned(),
                    now,
                    limit: slice,
                    max_attempts: retry.max_attempts,
                    lease_ttl: worker.lease_ttl,
                    execution_timeout: worker.execution_timeout,
                })
                .await?;
            if claims.is_empty() {
                break;
            }
            remaining -= claims.len();
            summary.claimed_count += claims.len();
            let mut tasks = tokio::task::JoinSet::new();
            for claimed in claims {
                let service = self.clone();
                let store = self.deps.background_jobs.clone();
                let heartbeat_claim = claimed.claim.clone();
                let lease_ttl = worker.lease_ttl;
                let retry = retry.clone();
                tasks.spawn(async move {
                    let renew_claim = heartbeat_claim.clone();
                    run_with_lease_heartbeat(
                        lease_ttl,
                        move |heartbeat_now| {
                            let store = store.clone();
                            let claim = renew_claim.clone();
                            async move {
                                store
                                    .renew_background_job_lease(BackgroundJobLeaseRenewRequest {
                                        claim,
                                        now: heartbeat_now,
                                        renewed_until: heartbeat_now + lease_ttl,
                                    })
                                    .await
                            }
                        },
                        async move {
                            let mut result = SchedulerTickResult {
                                executed_job_count: 1,
                                failed_job_count: 0,
                                claimed_job_count: 1,
                                retry_scheduled_count: 0,
                                dead_lettered_count: 0,
                                recovery_required_count: 0,
                                stale_fence_count: 0,
                            };
                            service
                                .execute_claimed_background_job(claimed, now, &retry, &mut result)
                                .await;
                            Ok(SchedulerClaimOutcome {
                                executed_count: result.executed_job_count,
                                failed_count: result.failed_job_count,
                                retry_scheduled_count: result.retry_scheduled_count,
                                dead_lettered_count: result.dead_lettered_count,
                                recovery_required_count: result.recovery_required_count,
                                stale_fence_count: result.stale_fence_count,
                            })
                        },
                    )
                    .await
                });
            }
            while let Some(joined) = tasks.join_next().await {
                match joined {
                    Ok(LeaseBoundWorkOutcome::Completed(Ok(outcome))) => {
                        summary.fold_claim(outcome)
                    }
                    Ok(LeaseBoundWorkOutcome::LeaseLost) => {
                        summary.stale_fence_count += 1;
                        summary.recovery_required_count += 1;
                    }
                    Ok(LeaseBoundWorkOutcome::HeartbeatFailed(error)) => {
                        let _ = error;
                        summary.failed_count += 1;
                        summary.recovery_required_count += 1;
                    }
                    Ok(LeaseBoundWorkOutcome::Completed(Err(_))) | Err(_) => {
                        summary.failed_count += 1;
                        summary.recovery_required_count += 1;
                    }
                }
            }
        }
        Ok(summary)
    }
    pub(crate) async fn register_memory_archivist_threshold_check(
        &self,
        task: &TaskRecord,
    ) -> Result<Option<BackgroundJobRecord>> {
        const JOB_TYPE: &str = "memory_deposition.threshold_check";
        const ACTIVE_QUERY_LIMIT: usize = 1;

        if !self.deps.memory_deposition_policy.enabled
            || self.deps.memory_deposition_policy.preset != MemoryArchivistPreset::Threshold
            || !self.deps.memory_deposition_policy.thresholds.enabled
            || task.lifecycle_state != TaskLifecycleState::Completed
            || task.input_text.starts_with("memory archivist ")
        {
            return Ok(None);
        }
        if !self
            .deps
            .background_jobs
            .list_active_background_jobs_for_session_by_type(
                &task.session_id,
                JOB_TYPE,
                ACTIVE_QUERY_LIMIT,
            )
            .await?
            .is_empty()
        {
            return Ok(None);
        }

        let now = OffsetDateTime::now_utc();
        let check_task = self
            .deps
            .tasks
            .create_task(TaskRecord {
                task_id: TaskId(Uuid::new_v4()),
                session_id: task.session_id.clone(),
                turn_id: String::new(),
                workspace_id: task.workspace_id.clone(),
                input_text: "memory archivist threshold evaluation".to_owned(),
                lifecycle_state: TaskLifecycleState::Planned,
                created_at: now,
                updated_at: now,
            })
            .await?;
        let job = self
            .deps
            .background_jobs
            .create_background_job(BackgroundJobRecord {
                background_job_id: BackgroundJobId(Uuid::new_v4()),
                task_id: check_task.task_id,
                session_id: task.session_id.clone(),
                job_type: JOB_TYPE.to_owned(),
                payload_json: json!({
                    "schema_version": "v0.8.5-m3-threshold-check-v1",
                    "workspace_id": task.workspace_id,
                    "session_id": task.session_id.0.to_string(),
                })
                .to_string(),
                due_at: now,
                lifecycle_state: BackgroundJobLifecycleState::Pending,
                output_json: None,
                last_error: None,
                created_at: now,
                updated_at: now,
                started_at: None,
                finished_at: None,
            })
            .await?;
        Ok(Some(job))
    }

    pub(crate) async fn enqueue_memory_archivist_for_test(
        &self,
        session_id: String,
        workspace_id: String,
    ) -> Result<BackgroundJobSnapshot> {
        let session_id = zen_agent_domain::SessionId(Uuid::parse_str(&session_id)?);
        let now = OffsetDateTime::now_utc();
        let task = self
            .deps
            .tasks
            .create_task(TaskRecord {
                task_id: TaskId(Uuid::new_v4()),
                session_id: session_id.clone(),
                turn_id: String::new(),
                workspace_id: workspace_id.clone(),
                input_text: "memory archivist background extraction".to_owned(),
                lifecycle_state: TaskLifecycleState::Planned,
                created_at: now,
                updated_at: now,
            })
            .await?;
        let payload_json = json!({
            "schema_version": "v0.8.3-m2-archivist-job-v1",
            "workspace_id": workspace_id,
            "session_id": session_id.0.to_string(),
        })
        .to_string();
        let job = self
            .deps
            .background_jobs
            .create_background_job(BackgroundJobRecord {
                background_job_id: BackgroundJobId(Uuid::new_v4()),
                task_id: task.task_id,
                session_id,
                job_type: "memory_deposition.archivist".to_owned(),
                payload_json,
                due_at: now,
                lifecycle_state: BackgroundJobLifecycleState::Pending,
                output_json: None,
                last_error: None,
                created_at: now,
                updated_at: now,
                started_at: None,
                finished_at: None,
            })
            .await?;
        build_background_job_snapshot(&job)
    }

    pub(crate) async fn cancel_task(
        &self,
        task_id: String,
        note: String,
    ) -> Result<TaskRuntimeSnapshot> {
        self.cancel_task_scoped(None, task_id, note).await
    }
    pub(crate) async fn cancel_task_for_owner(
        &self,
        owner: zen_agent_domain::UserId,
        task_id: String,
        note: String,
    ) -> Result<TaskRuntimeSnapshot> {
        self.cancel_task_scoped(Some(owner), task_id, note).await
    }
    async fn cancel_task_scoped(
        &self,
        owner: Option<zen_agent_domain::UserId>,
        task_id: String,
        note: String,
    ) -> Result<TaskRuntimeSnapshot> {
        let task_id = TaskId(Uuid::parse_str(&task_id)?);
        let task = match owner.as_ref() {
            Some(owner) => self.deps.tasks.get_task_for_owner(owner, &task_id).await?,
            None => self.deps.tasks.get_task(&task_id).await?,
        }
        .ok_or_else(|| anyhow!("team.resource.not_found"))?;
        let session_id = task.session_id.clone();
        let mut next_sequence_no = self.deps.journal.list(&session_id).await?.len() as i64 + 1;

        match task.lifecycle_state {
            TaskLifecycleState::Queued | TaskLifecycleState::Planned => {}
            TaskLifecycleState::WaitingApproval => {}
            TaskLifecycleState::Completed
            | TaskLifecycleState::Failed
            | TaskLifecycleState::Canceled => return Err(anyhow!("task already terminal")),
            TaskLifecycleState::Executing | TaskLifecycleState::WaitingTool => {
                return Err(anyhow!("task cannot be canceled while executing"));
            }
        }

        if task.lifecycle_state == TaskLifecycleState::Planned {
            for mut job in self
                .deps
                .background_jobs
                .list_task_background_jobs(&task.task_id)
                .await?
            {
                if job.lifecycle_state != BackgroundJobLifecycleState::Pending {
                    continue;
                }
                job.lifecycle_state = BackgroundJobLifecycleState::Canceled;
                job.last_error = Some(note.clone());
                job.updated_at = OffsetDateTime::now_utc();
                job.finished_at = Some(job.updated_at);
                persist_background_job_administrative_change(
                    self.deps.background_jobs.as_ref(),
                    job,
                )
                .await?;
            }
        }

        if task.lifecycle_state == TaskLifecycleState::WaitingApproval {
            if let Some(scoped) = &self.deps.scoped_approvals {
                scoped.discard_turn(&task.session_id, &task.turn_id)?;
            }
            // A scoped prompt/policy request is denied on the single authority;
            // historical rows remain read-only.
            let scoped_denied = match &self.deps.scoped_approvals {
                Some(scoped) => {
                    scoped
                        .deny_pending_for_task(&task.task_id, &note, OffsetDateTime::now_utc())
                        .await?
                }
                None => None,
            };
            if let Some(denied) = scoped_denied {
                self.append_scoped_approval_resolved_event(
                    &denied,
                    &task,
                    &mut next_sequence_no,
                    note.clone(),
                )
                .await?;
            }
        }

        let canceled = self
            .transition_record_and_runtime_event_scoped(
                owner.as_ref(),
                &session_id,
                task,
                TaskLifecycleState::Canceled,
                &format!("operator canceled: {note}"),
                &mut next_sequence_no,
            )
            .await?;
        self.build_runtime_snapshot(canceled).await
    }

    pub(crate) async fn converge_turn_for_cancellation(
        &self,
        session_id: &zen_agent_domain::SessionId,
        turn_id: &str,
        reason: &str,
    ) -> Result<TurnCancellationTaskOutcome> {
        let task = self
            .deps
            .tasks
            .get_task_for_turn(session_id, turn_id)
            .await?
            .ok_or_else(|| anyhow!("task not found for turn cancellation"))?;
        let mut next_sequence_no = self
            .deps
            .journal
            .list(session_id)
            .await?
            .into_iter()
            .map(|event| event.sequence_no)
            .max()
            .unwrap_or(0)
            + 1;

        if task.lifecycle_state == TaskLifecycleState::WaitingApproval {
            if let Some(scoped) = &self.deps.scoped_approvals {
                scoped.discard_turn(session_id, turn_id)?;
            }
            // Deny the scoped prompt/policy request on the single authority; only
            // historical approvals cannot authorize or receive runtime mutations.
            let scoped_denied = match &self.deps.scoped_approvals {
                Some(scoped) => {
                    scoped
                        .deny_pending_for_task(&task.task_id, reason, OffsetDateTime::now_utc())
                        .await?
                }
                None => None,
            };
            if let Some(denied) = scoped_denied {
                self.append_scoped_approval_resolved_event(
                    &denied,
                    &task,
                    &mut next_sequence_no,
                    reason.to_owned(),
                )
                .await?;
            }
        }

        let mut last_tool_call_id = None;
        for mut tool_call in self
            .deps
            .tool_calls
            .list_task_tool_calls(&task.task_id)
            .await?
        {
            last_tool_call_id = Some(tool_call.tool_call_id.0.to_string());
            if !matches!(
                tool_call.lifecycle_state,
                ToolCallLifecycleState::Requested | ToolCallLifecycleState::Running
            ) {
                continue;
            }
            tool_call.lifecycle_state = ToolCallLifecycleState::Failed;
            tool_call.output_json =
                Some(json!({"outcome": "FAILED", "reason": reason, "cancelled": true}).to_string());
            tool_call.updated_at = OffsetDateTime::now_utc();
            let failed = self.deps.tool_calls.update_tool_call(tool_call).await?;
            self.deps
                .journal
                .append(
                    session_id,
                    &mut next_sequence_no,
                    RuntimeEventKind::ToolCallFailed,
                    serde_json::to_string(&ToolCallCompletedPayload {
                        tool_call_id: failed.tool_call_id.0.to_string(),
                        task_id: task.task_id.0.to_string(),
                        turn_id: task.turn_id.clone(),
                        tool_name: failed.tool_name,
                        outcome: ToolRuntimeOutcome::Failed.as_str().to_owned(),
                        output_json: failed.output_json.unwrap_or_default(),
                        output_projection_json: None,
                    })?,
                )
                .await?;
        }

        let task = if task.lifecycle_state == TaskLifecycleState::Canceled {
            task
        } else {
            self.transition_record_and_runtime_event(
                session_id,
                task,
                TaskLifecycleState::Canceled,
                reason,
                &mut next_sequence_no,
            )
            .await?
        };
        Ok(TurnCancellationTaskOutcome {
            task,
            last_tool_call_id,
            next_sequence_no,
        })
    }

    pub(crate) async fn register_background_prompt(
        &self,
        session: zen_agent_domain::SessionRecord,
        planned_task: TaskRecord,
        job_type: String,
        payload_json: String,
        sequence_start: i64,
    ) -> Result<SubmitPromptResult> {
        let now = OffsetDateTime::now_utc();
        let background_job = self
            .deps
            .background_jobs
            .create_background_job(BackgroundJobRecord {
                background_job_id: BackgroundJobId(Uuid::new_v4()),
                task_id: planned_task.task_id.clone(),
                session_id: session.session_id.clone(),
                job_type,
                payload_json,
                due_at: now,
                lifecycle_state: BackgroundJobLifecycleState::Pending,
                output_json: None,
                last_error: None,
                created_at: now,
                updated_at: now,
                started_at: None,
                finished_at: None,
            })
            .await?;
        let mut next_sequence_no = sequence_start;
        let scheduled_event = self
            .deps
            .journal
            .append(
                &session.session_id,
                &mut next_sequence_no,
                RuntimeEventKind::BackgroundJobScheduled,
                serde_json::to_string(&BackgroundJobScheduledPayload {
                    background_job_id: background_job.background_job_id.0.to_string(),
                    task_id: planned_task.task_id.0.to_string(),
                    job_type: background_job.job_type.clone(),
                    due_at: format_rfc3339(background_job.due_at)?,
                })?,
            )
            .await?;
        Ok(SubmitPromptResult {
            session_id: session.session_id.0.to_string(),
            turn_id: planned_task.turn_id.clone(),
            lifecycle_state: session.lifecycle_state.as_str().to_owned(),
            workspace_id: session.workspace_id,
            assistant_text: String::new(),
            runtime_event_count: sequence_start as usize,
            last_event_type: Some(scheduled_event.event_kind.as_str().to_owned()),
            task_id: planned_task.task_id.0.to_string(),
            task_lifecycle_state: planned_task.lifecycle_state.as_str().to_owned(),
            approval_request_id: None,
            approval_request_state: None,
            background_job_id: Some(background_job.background_job_id.0.to_string()),
            background_job_state: Some(background_job.lifecycle_state.as_str().to_owned()),
        })
    }

    async fn execute_claimed_background_job(
        &self,
        claimed: ClaimedBackgroundJob,
        now: OffsetDateTime,
        retry: &SchedulerRetryConfig,
        result: &mut SchedulerTickResult,
    ) {
        let task = match self.deps.tasks.get_task(&claimed.job.task_id).await {
            Ok(Some(task)) => task,
            Ok(None) => {
                self.persist_claim_failure(
                    &claimed,
                    None,
                    now,
                    "task not found for background job".to_owned(),
                    SchedulerFailureClass::PermanentInput,
                    retry,
                    result,
                )
                .await;
                return;
            }
            Err(error) => {
                self.persist_claim_failure(
                    &claimed,
                    None,
                    now,
                    error.to_string(),
                    SchedulerFailureClass::RetryableDependency,
                    retry,
                    result,
                )
                .await;
                return;
            }
        };
        let authorization = async {
            anyhow::ensure!(
                claimed.job.session_id == task.session_id,
                "team.execution.denied"
            );
            let payload: serde_json::Value = serde_json::from_str(&claimed.job.payload_json)?;
            if let Some(workspace) = payload.get("workspace_id") {
                anyhow::ensure!(
                    workspace.as_str() == Some(task.workspace_id.as_str()),
                    "team.execution.denied"
                );
            }
            if let Some(session) = payload.get("session_id") {
                anyhow::ensure!(
                    session.as_str() == Some(task.session_id.0.to_string().as_str()),
                    "team.execution.denied"
                );
            }

            let actor = self
                .deps
                .sessions
                .restore_execution_actor(&task.task_id)
                .await?;
            self.deps
                .sessions
                .authorize_execution(&task, actor.as_ref())
                .await
        }
        .await;
        if let Err(error) = authorization {
            self.persist_claim_failure(
                &claimed,
                Some(task),
                now,
                error.to_string(),
                SchedulerFailureClass::PolicyBlocked,
                retry,
                result,
            )
            .await;
            return;
        }
        if let Err(error) = Self::validate_claimed_background_job(&claimed.job) {
            self.persist_claim_failure(
                &claimed,
                Some(task),
                now,
                error.to_string(),
                SchedulerFailureClass::PermanentInput,
                retry,
                result,
            )
            .await;
            return;
        }

        match self
            .deps
            .background_jobs
            .begin_background_job_execution(claimed.claim.clone(), now)
            .await
        {
            Ok(SchedulerMutationOutcome::Applied) => {}
            Ok(SchedulerMutationOutcome::StaleFence) => {
                result.stale_fence_count += 1;
                return;
            }
            Ok(_) | Err(_) => {
                result.failed_job_count += 1;
                return;
            }
        }

        let mut next_sequence_no = match self.deps.journal.list(&claimed.job.session_id).await {
            Ok(events) => {
                events
                    .iter()
                    .map(|event| event.sequence_no)
                    .max()
                    .unwrap_or(0)
                    + 1
            }
            Err(error) => {
                self.persist_claim_failure(
                    &claimed,
                    Some(task),
                    now,
                    error.to_string(),
                    SchedulerFailureClass::OutcomeUnknown,
                    retry,
                    result,
                )
                .await;
                return;
            }
        };
        if let Err(error) = self
            .deps
            .journal
            .append(
                &claimed.job.session_id,
                &mut next_sequence_no,
                RuntimeEventKind::BackgroundJobStarted,
                match serde_json::to_string(&BackgroundJobStartedPayload {
                    background_job_id: claimed.job.background_job_id.0.to_string(),
                    task_id: claimed.job.task_id.0.to_string(),
                    job_type: claimed.job.job_type.clone(),
                }) {
                    Ok(payload) => payload,
                    Err(error) => {
                        self.persist_claim_failure(
                            &claimed,
                            Some(task),
                            now,
                            error.to_string(),
                            SchedulerFailureClass::OutcomeUnknown,
                            retry,
                            result,
                        )
                        .await;
                        return;
                    }
                },
            )
            .await
        {
            self.persist_claim_failure(
                &claimed,
                Some(task),
                now,
                error.to_string(),
                SchedulerFailureClass::OutcomeUnknown,
                retry,
                result,
            )
            .await;
            return;
        }
        // Only dedicated background-prompt tasks (PLANNED) may have their lifecycle driven by
        // the scheduler. Sidecar jobs (e.g. memory_evidence.*) attached to a live chat task
        // must not steal WAITING_APPROVAL / EXECUTING turns.
        let drives_task_lifecycle = background_job_drives_task_lifecycle(&task.lifecycle_state);
        let executing_task = if drives_task_lifecycle {
            match self
                .transition_record_and_runtime_event(
                    &claimed.job.session_id,
                    task,
                    TaskLifecycleState::Executing,
                    "background job started",
                    &mut next_sequence_no,
                )
                .await
            {
                Ok(task) => task,
                Err(error) => {
                    self.persist_claim_failure(
                        &claimed,
                        None,
                        now,
                        error.to_string(),
                        SchedulerFailureClass::OutcomeUnknown,
                        retry,
                        result,
                    )
                    .await;
                    return;
                }
            }
        } else {
            task
        };

        let execution = if claimed.job.job_type == "memory_deposition.threshold_check" {
            self.execute_memory_archivist_threshold_check(&claimed.job)
                .await
        } else if claimed.job.job_type == "memory_deposition.archivist" {
            self.execute_memory_archivist_job(&claimed.job).await
        } else {
            execute_deterministic_background_job(&claimed.job)
        };

        match execution {
            Ok((assistant_text, output_json)) => {
                if drives_task_lifecycle {
                    if let Err(error) = self
                        .deps
                        .journal
                        .append(
                            &claimed.job.session_id,
                            &mut next_sequence_no,
                            RuntimeEventKind::AssistantTurnCompleted,
                            match serde_json::to_string(&AssistantTurnCompletedPayload {
                                task_id: executing_task.task_id.0.to_string(),
                                turn_id: String::new(),
                                assistant_text,
                            }) {
                                Ok(payload) => payload,
                                Err(error) => {
                                    self.persist_claim_failure(
                                        &claimed,
                                        Some(executing_task),
                                        now,
                                        error.to_string(),
                                        SchedulerFailureClass::OutcomeUnknown,
                                        retry,
                                        result,
                                    )
                                    .await;
                                    return;
                                }
                            },
                        )
                        .await
                    {
                        self.persist_claim_failure(
                            &claimed,
                            Some(executing_task),
                            now,
                            error.to_string(),
                            SchedulerFailureClass::OutcomeUnknown,
                            retry,
                            result,
                        )
                        .await;
                        return;
                    }
                    if let Err(error) = self
                        .transition_record_and_runtime_event(
                            &claimed.job.session_id,
                            executing_task.clone(),
                            TaskLifecycleState::Completed,
                            "background job completed",
                            &mut next_sequence_no,
                        )
                        .await
                    {
                        self.persist_claim_failure(
                            &claimed,
                            None,
                            now,
                            error.to_string(),
                            SchedulerFailureClass::OutcomeUnknown,
                            retry,
                            result,
                        )
                        .await;
                        return;
                    }
                }
                match self
                    .deps
                    .background_jobs
                    .complete_background_job(BackgroundJobCompletionRequest {
                        claim: claimed.claim.clone(),
                        completed_at: now,
                        output_json: output_json.clone(),
                    })
                    .await
                {
                    Ok(SchedulerMutationOutcome::Applied) => {
                        let _ = self
                            .deps
                            .journal
                            .append(
                                &claimed.job.session_id,
                                &mut next_sequence_no,
                                RuntimeEventKind::BackgroundJobCompleted,
                                serde_json::to_string(&BackgroundJobCompletedPayload {
                                    background_job_id: claimed.job.background_job_id.0.to_string(),
                                    outcome: BackgroundJobLifecycleState::Succeeded
                                        .as_str()
                                        .to_owned(),
                                    output_json,
                                })
                                .unwrap_or_else(|_| "{}".to_owned()),
                            )
                            .await;
                    }
                    Ok(SchedulerMutationOutcome::StaleFence) => {
                        result.stale_fence_count += 1;
                    }
                    Ok(_) | Err(_) => {
                        result.failed_job_count += 1;
                    }
                }
            }
            Err(error) => {
                self.persist_claim_failure(
                    &claimed,
                    Some(executing_task),
                    now,
                    error.to_string(),
                    SchedulerFailureClass::OutcomeUnknown,
                    retry,
                    result,
                )
                .await;
            }
        }
    }

    fn validate_claimed_background_job(job: &BackgroundJobRecord) -> Result<()> {
        match job.job_type.as_str() {
            "memory_deposition.threshold_check" | "memory_deposition.archivist" => {
                let payload: serde_json::Value = serde_json::from_str(&job.payload_json)?;
                anyhow::ensure!(
                    payload
                        .get("workspace_id")
                        .and_then(|value| value.as_str())
                        .is_some(),
                    "background job payload missing workspace_id"
                );
                Ok(())
            }
            _ => execute_deterministic_background_job(job).map(|_| ()),
        }
    }

    async fn persist_claim_failure(
        &self,
        claimed: &ClaimedBackgroundJob,
        task: Option<TaskRecord>,
        now: OffsetDateTime,
        error: String,
        failure_class: SchedulerFailureClass,
        retry: &SchedulerRetryConfig,
        result: &mut SchedulerTickResult,
    ) {
        result.failed_job_count += 1;
        let disposition = retry_disposition(
            failure_class,
            claimed.claim.attempt_no,
            claimed.execution.max_attempts,
        );
        let next_attempt_at =
            (disposition == SchedulerRetryDisposition::RetryScheduled).then(|| {
                retry_due_at(
                    &claimed.job.background_job_id,
                    claimed.claim.attempt_no,
                    now,
                    retry,
                )
            });
        let recovery_note = (disposition == SchedulerRetryDisposition::RecoveryRequired)
            .then(|| "scheduler.recovery.non_idempotent_outcome_unknown".to_owned());
        let error_code = match failure_class {
            SchedulerFailureClass::RetryableDependency => {
                "scheduler.background.retryable_dependency"
            }
            SchedulerFailureClass::PermanentInput => "scheduler.background.permanent_input",
            SchedulerFailureClass::PolicyBlocked => "scheduler.background.policy_blocked",
            SchedulerFailureClass::LeaseLost => "scheduler.background.lease_lost",
            SchedulerFailureClass::OutcomeUnknown => "scheduler.background.outcome_unknown",
        };
        let outcome = self
            .deps
            .background_jobs
            .fail_background_job(BackgroundJobFailureRequest {
                claim: claimed.claim.clone(),
                failed_at: now,
                error_code: error_code.to_owned(),
                sanitized_error: sanitize_scheduler_error(&error),
                failure_class,
                retry_disposition: disposition,
                next_attempt_at,
                recovery_note,
            })
            .await;
        match outcome {
            Ok(SchedulerMutationOutcome::Applied) => match disposition {
                SchedulerRetryDisposition::RetryScheduled => result.retry_scheduled_count += 1,
                SchedulerRetryDisposition::DeadLettered | SchedulerRetryDisposition::NoRetry => {
                    result.dead_lettered_count += 1;
                    if let Some(task) = task {
                        if let Ok(events) = self.deps.journal.list(&claimed.job.session_id).await {
                            let mut next_sequence_no = events
                                .iter()
                                .map(|event| event.sequence_no)
                                .max()
                                .unwrap_or(0)
                                + 1;
                            let _ = self
                                .transition_record_and_runtime_event(
                                    &claimed.job.session_id,
                                    task,
                                    TaskLifecycleState::Failed,
                                    "background job failed",
                                    &mut next_sequence_no,
                                )
                                .await;
                            let _ = self
                                .deps
                                .journal
                                .append(
                                    &claimed.job.session_id,
                                    &mut next_sequence_no,
                                    RuntimeEventKind::BackgroundJobCompleted,
                                    serde_json::to_string(&BackgroundJobCompletedPayload {
                                        background_job_id: claimed
                                            .job
                                            .background_job_id
                                            .0
                                            .to_string(),
                                        outcome: BackgroundJobLifecycleState::Failed
                                            .as_str()
                                            .to_owned(),
                                        output_json: json!({ "error": error }).to_string(),
                                    })
                                    .unwrap_or_else(|_| "{}".to_owned()),
                                )
                                .await;
                        }
                    }
                }
                SchedulerRetryDisposition::RecoveryRequired => {
                    result.recovery_required_count += 1;
                }
            },
            Ok(SchedulerMutationOutcome::StaleFence) => result.stale_fence_count += 1,
            Ok(_) | Err(_) => {}
        }
    }
    async fn execute_memory_archivist_job(
        &self,
        job: &BackgroundJobRecord,
    ) -> Result<(String, String)> {
        let payload: serde_json::Value = serde_json::from_str(&job.payload_json)?;
        let workspace_id = payload["workspace_id"]
            .as_str()
            .ok_or_else(|| anyhow!("archivist job missing workspace_id"))?
            .to_owned();
        let session_id = payload["session_id"].as_str().map(str::to_owned);
        let trigger = payload["trigger"].as_str().unwrap_or("background");
        if !self
            .archivist_running
            .lock()
            .expect("memory archivist guard poisoned")
            .insert(workspace_id.clone())
        {
            let run = self
                .persist_degraded_archivist_run(
                    workspace_id,
                    &job.session_id,
                    trigger,
                    MemoryDepositionDegradedReason::ReentrySuppressed,
                )
                .await?;
            return Ok((String::new(), memory_archivist_output_json(&run)));
        }

        let timeout_ms = self.archivist_timeout_ms(trigger);
        let execution = tokio::time::timeout(
            std::time::Duration::from_millis(timeout_ms),
            self.run_memory_archivist_background_job(trigger, workspace_id.clone(), session_id),
        )
        .await;
        self.archivist_running
            .lock()
            .expect("memory archivist guard poisoned")
            .remove(&workspace_id);
        let run = match execution {
            Ok(Ok(run)) => run,
            Ok(Err(_)) => {
                self.persist_degraded_archivist_run(
                    workspace_id,
                    &job.session_id,
                    trigger,
                    MemoryDepositionDegradedReason::ExtractionFailed,
                )
                .await?
            }
            Err(_) => {
                self.persist_degraded_archivist_run(
                    workspace_id,
                    &job.session_id,
                    trigger,
                    MemoryDepositionDegradedReason::Timeout,
                )
                .await?
            }
        };
        Ok((String::new(), memory_archivist_output_json(&run)))
    }

    fn archivist_timeout_ms(&self, trigger: &str) -> u64 {
        if trigger == "threshold" {
            self.deps.memory_deposition_policy.thresholds.timeout_ms
        } else {
            self.deps.memory_deposition_policy.timeout_ms
        }
    }

    async fn persist_degraded_archivist_run(
        &self,
        workspace_id: String,
        session_id: &zen_agent_domain::SessionId,
        trigger: &str,
        reason: MemoryDepositionDegradedReason,
    ) -> Result<MemoryDepositionRunSummary> {
        let mut run = MemoryDepositionRunSummary::new(
            workspace_id,
            trigger.to_owned(),
            0,
            0,
            0,
            0,
            0,
            OffsetDateTime::now_utc(),
        )?;
        run.session_id = Some(session_id.clone());
        run.degraded_count = 1;
        run.degraded_reason = Some(reason);
        self.deps
            .memory_deposition
            .persist_memory_deposition_run(run)
            .await
    }

    async fn execute_memory_archivist_threshold_check(
        &self,
        job: &BackgroundJobRecord,
    ) -> Result<(String, String)> {
        let payload: serde_json::Value = serde_json::from_str(&job.payload_json)?;
        let workspace_id = payload["workspace_id"]
            .as_str()
            .ok_or_else(|| anyhow!("threshold check missing workspace_id"))?;
        let progress = self
            .deps
            .memory_deposition
            .get_memory_archivist_progress(workspace_id, &job.session_id)
            .await?;
        let after = progress.as_ref().map_or(0, |p| p.scanned_through_sequence);
        let latest = self
            .deps
            .journal
            .archivist_latest_sequence(&job.session_id)
            .await?;
        let pending = progress.as_ref().and_then(|p| p.pending_through_sequence);
        let through = pending.unwrap_or(latest);
        let metrics = self
            .deps
            .journal
            .archivist_metrics(&job.session_id, after, through)
            .await?;
        let turn_count = metrics.completed_turns;
        let tool_call_count = metrics.completed_tool_calls;
        // The persisted policy name is historical: this metric remains UTF-8 bytes.
        let token_growth = metrics.payload_utf8_bytes.min(u32::MAX as u64) as u32;
        let turns_since_last_archivist = metrics.completed_turns;
        let max_events = self
            .deps
            .memory_deposition_policy
            .thresholds
            .max_source_events as usize;
        let bounded = self
            .deps
            .journal
            .archivist_page(
                &job.session_id,
                latest.saturating_sub(max_events as i64),
                latest,
                max_events,
            )
            .await?;
        let extraction_running_for_workspace = self
            .archivist_running
            .lock()
            .expect("memory archivist guard poisoned")
            .contains(workspace_id);
        let extraction_in_progress = extraction_running_for_workspace
            || !self
                .deps
                .background_jobs
                .list_active_background_jobs_for_session_by_type(
                    &job.session_id,
                    "memory_deposition.archivist",
                    1,
                )
                .await?
                .is_empty();
        let context_pressure_basis_points = bounded.iter().rev().find_map(|event| {
            if event.event_kind != RuntimeEventKind::ContextSignalEmitted {
                return None;
            }
            let signal =
                serde_json::from_str::<ContextSignalEmittedPayload>(&event.payload_json).ok()?;
            (signal.max_context_units > 0).then(|| {
                signal
                    .used_context_units
                    .saturating_mul(10_000)
                    .saturating_div(signal.max_context_units)
                    .min(10_000) as u16
            })
        });
        let evaluation = evaluate_memory_archivist_threshold(
            &self.deps.memory_deposition_policy,
            MemoryArchivistThresholdInput {
                turn_count,
                tool_call_count,
                context_pressure_basis_points,
                token_growth,
                turns_since_last_archivist,
                extraction_in_progress,
            },
        );

        let pending_continuation = pending.is_some()
            && !extraction_in_progress
            && self.deps.memory_deposition_policy.enabled
            && self.deps.memory_deposition_policy.thresholds.enabled
            && self.deps.memory_deposition_policy.preset.allows_threshold();
        let fired = evaluation.fired || pending_continuation;
        if fired {
            self.enqueue_threshold_memory_archivist(
                &job.session_id,
                workspace_id,
                OffsetDateTime::now_utc(),
                "threshold",
            )
            .await?;
        }
        Ok((
            String::new(),
            json!({
                "status": "threshold_evaluated",
                "outcome": if pending_continuation { "pending_window_continuation" } else { evaluation.outcome.as_str() },
                "fired": fired,
                "pending_window_continuation": pending_continuation,
                "turn_count": turn_count,
                "tool_call_count": tool_call_count,
                "context_pressure_basis_points": context_pressure_basis_points,
                "token_growth": token_growth,
                "turns_since_last_archivist": turns_since_last_archivist,
                "extraction_in_progress": extraction_in_progress,
            })
            .to_string(),
        ))
    }

    async fn enqueue_threshold_memory_archivist(
        &self,
        session_id: &zen_agent_domain::SessionId,
        workspace_id: &str,
        now: OffsetDateTime,
        trigger: &str,
    ) -> Result<Option<BackgroundJobRecord>> {
        const JOB_TYPE: &str = "memory_deposition.archivist";
        if !self
            .deps
            .background_jobs
            .list_active_background_jobs_for_session_by_type(session_id, JOB_TYPE, 1)
            .await?
            .is_empty()
        {
            return Ok(None);
        }
        let task = self
            .deps
            .tasks
            .create_task(TaskRecord {
                task_id: TaskId(Uuid::new_v4()),
                session_id: session_id.clone(),
                turn_id: String::new(),
                workspace_id: workspace_id.to_owned(),
                input_text: format!("memory archivist {trigger} extraction"),
                lifecycle_state: TaskLifecycleState::Planned,
                created_at: now,
                updated_at: now,
            })
            .await?;
        let job = self
            .deps
            .background_jobs
            .create_background_job(BackgroundJobRecord {
                background_job_id: BackgroundJobId(Uuid::new_v4()),
                task_id: task.task_id,
                session_id: session_id.clone(),
                job_type: JOB_TYPE.to_owned(),
                payload_json: json!({
                    "schema_version": "v0.8.5-m3-threshold-archivist-v1",
                    "workspace_id": workspace_id,
                    "session_id": session_id.0.to_string(),
                    "trigger": trigger,
                })
                .to_string(),
                due_at: now,
                lifecycle_state: BackgroundJobLifecycleState::Pending,
                output_json: None,
                last_error: None,
                created_at: now,
                updated_at: now,
                started_at: None,
                finished_at: None,
            })
            .await?;
        Ok(Some(job))
    }

    async fn run_memory_archivist_background_job(
        &self,
        trigger: &str,
        workspace_id: String,
        session_id: Option<String>,
    ) -> Result<MemoryDepositionRunSummary> {
        let now = OffsetDateTime::now_utc();
        if !self.deps.memory_deposition_policy.enabled
            || self.deps.memory_deposition_policy.archivist_mode
                != MemoryArchivistMode::Deterministic
        {
            return MemoryDepositionRunSummary::new(
                workspace_id,
                trigger.to_owned(),
                0,
                0,
                0,
                1,
                0,
                now,
            );
        }

        crate::memory::workflow::archivist_page::run_archivist_page(
            self.deps.journal.as_ref(),
            self.deps.memory_deposition.as_ref(),
            self.deps.learning_intents.as_ref(),
            &self.deps.memory_deposition_policy,
            workspace_id,
            session_id,
            trigger,
        )
        .await
    }

    pub(crate) async fn transition_record(
        &self,
        task: TaskRecord,
        next: TaskLifecycleState,
        reason: &str,
    ) -> Result<TaskRecord> {
        self.transition_record_scoped(None, task, next, reason)
            .await
    }
    async fn transition_record_scoped(
        &self,
        owner: Option<&zen_agent_domain::UserId>,
        task: TaskRecord,
        next: TaskLifecycleState,
        reason: &str,
    ) -> Result<TaskRecord> {
        if !task.lifecycle_state.can_transition_to(next.clone()) {
            return Err(anyhow!("invalid task transition"));
        }
        let previous = task.lifecycle_state.as_str().to_owned();
        let task_id = task.task_id.clone();
        let mut updated = task;
        updated.lifecycle_state = next.clone();
        updated.updated_at = OffsetDateTime::now_utc();
        let updated = match owner {
            Some(owner) => {
                self.deps
                    .tasks
                    .update_task_for_owner(owner, updated)
                    .await?
            }
            None => self.deps.tasks.update_task(updated).await?,
        };
        let sequence_no = self
            .deps
            .task_events
            .list_task_events(&task_id)
            .await?
            .len() as i64
            + 1;
        self.deps
            .task_events
            .append_task_event(TaskEventRecord {
                event_id: TaskEventId(Uuid::new_v4()),
                task_id,
                sequence_no,
                event_kind: TaskEventKind::TaskTransitioned,
                payload_json: serde_json::to_string(&TaskTransitionedPayload {
                    from_state: previous,
                    to_state: next.as_str().to_owned(),
                    reason: reason.to_owned(),
                })?,
                recorded_at: OffsetDateTime::now_utc(),
            })
            .await?;
        Ok(updated)
    }

    async fn build_runtime_snapshot(&self, task: TaskRecord) -> Result<TaskRuntimeSnapshot> {
        let events = self
            .deps
            .task_events
            .list_task_events(&task.task_id)
            .await?;
        let latest_approval = self
            .deps
            .approvals
            .get_latest_approval_for_task(&task.task_id)
            .await?;
        let latest_background_job = self
            .deps
            .background_jobs
            .list_task_background_jobs(&task.task_id)
            .await?
            .into_iter()
            .last();
        let mut snapshot = build_task_snapshot(
            &task,
            &events,
            latest_approval.as_ref(),
            latest_background_job.as_ref(),
        );
        if let Some(scoped) = &self.deps.scoped_approvals {
            if let Some(approval) = scoped.latest_projection_for_task(&task.task_id).await? {
                snapshot.latest_approval_request_id = Some(approval.approval_request_id);
                snapshot.latest_approval_request_state = Some(approval.approval_state);
            }
        }
        if let Some(policy) = &self.deps.policy_tool_approvals {
            if let Some(approval) = policy.latest_for_task(&task.task_id).await? {
                snapshot.latest_approval_request_id = Some(approval.approval_request_id);
                snapshot.latest_approval_request_state = Some(approval.approval_state);
            }
        }
        Ok(snapshot)
    }

    async fn transition_record_and_runtime_event(
        &self,
        session_id: &zen_agent_domain::SessionId,
        task: TaskRecord,
        next: TaskLifecycleState,
        reason: &str,
        next_sequence_no: &mut i64,
    ) -> Result<TaskRecord> {
        self.transition_record_and_runtime_event_scoped(
            None,
            session_id,
            task,
            next,
            reason,
            next_sequence_no,
        )
        .await
    }
    async fn transition_record_and_runtime_event_scoped(
        &self,
        owner: Option<&zen_agent_domain::UserId>,
        session_id: &zen_agent_domain::SessionId,
        task: TaskRecord,
        next: TaskLifecycleState,
        reason: &str,
        next_sequence_no: &mut i64,
    ) -> Result<TaskRecord> {
        let previous = task.lifecycle_state.as_str().to_owned();
        let updated = self
            .transition_record_scoped(owner, task, next, reason)
            .await?;
        self.deps
            .journal
            .append(
                session_id,
                next_sequence_no,
                RuntimeEventKind::TaskStateChanged,
                serde_json::to_string(&TaskStateChangedPayload {
                    task_id: updated.task_id.0.to_string(),
                    from_state: previous,
                    to_state: updated.lifecycle_state.as_str().to_owned(),
                    reason: reason.to_owned(),
                })?,
            )
            .await?;
        Ok(updated)
    }

    fn task_event_snapshots(
        &self,
        events: Vec<TaskEventRecord>,
    ) -> Result<Vec<TaskEventDeltaSnapshot>> {
        events
            .into_iter()
            .map(|event| {
                Ok(TaskEventDeltaSnapshot {
                    sequence_no: event.sequence_no,
                    event_kind: event.event_kind.as_str().to_owned(),
                    payload_json: event.payload_json,
                    recorded_at: event
                        .recorded_at
                        .format(&time::format_description::well_known::Rfc3339)?,
                })
            })
            .collect()
    }
}

#[async_trait]
impl TaskDiagnosticsReader for TaskService {
    async fn read_session_task_diagnostics(
        &self,
        latest_task_id: Option<&str>,
        latest_approval_request_id: Option<&str>,
        latest_background_job_id: Option<&str>,
    ) -> Result<SessionTaskDiagnosticsInput> {
        let latest_task = match latest_task_id {
            Some(task_id) => self.get_task(task_id.to_owned()).await?,
            None => None,
        };
        let latest_approval = match latest_approval_request_id {
            Some(approval_request_id) => {
                self.get_approval_request(approval_request_id.to_owned())
                    .await?
            }
            None => None,
        };
        let latest_background_job = match latest_background_job_id {
            Some(background_job_id) => {
                self.get_background_job(background_job_id.to_owned())
                    .await?
            }
            None => None,
        };

        Ok(SessionTaskDiagnosticsInput {
            latest_task,
            latest_approval,
            latest_background_job,
        })
    }

    fn inspect_session_stuck_reason(
        &self,
        task_diagnostics: &SessionTaskDiagnosticsInput,
    ) -> Option<String> {
        build_latest_stuck_reason(
            task_diagnostics.latest_approval.as_ref(),
            task_diagnostics.latest_task.as_ref(),
            task_diagnostics.latest_background_job.as_ref(),
        )
    }
}

#[async_trait]
impl TaskCommands for TaskService {
    async fn create_prompt_task(
        &self,
        session: &zen_agent_domain::SessionRecord,
        prompt_text: String,
        reserved_task_id: Option<TaskId>,
        turn_id: String,
    ) -> Result<TaskExecutionState> {
        let now = OffsetDateTime::now_utc();
        let created = self
            .deps
            .tasks
            .create_task(TaskRecord {
                task_id: reserved_task_id.unwrap_or_else(|| TaskId(Uuid::new_v4())),
                session_id: session.session_id.clone(),
                turn_id: turn_id.clone(),
                workspace_id: session.workspace_id.clone(),
                input_text: prompt_text.clone(),
                lifecycle_state: TaskLifecycleState::Queued,
                created_at: now,
                updated_at: now,
            })
            .await;
        let task = match created {
            Ok(task) => task,
            Err(error) => {
                if self
                    .deps
                    .tasks
                    .get_task_for_turn(&session.session_id, &turn_id)
                    .await?
                    .is_some()
                {
                    return Err(anyhow!("prompt.turn_id.conflict"));
                }
                return Err(error);
            }
        };
        self.deps
            .task_events
            .append_task_event(TaskEventRecord {
                event_id: TaskEventId(Uuid::new_v4()),
                task_id: task.task_id.clone(),
                sequence_no: 1,
                event_kind: TaskEventKind::TaskCreated,
                payload_json: serde_json::to_string(&TaskCreatedPayload {
                    input_text: prompt_text,
                })?,
                recorded_at: now,
            })
            .await?;
        let task = self
            .transition_record(task, TaskLifecycleState::Planned, "prompt accepted")
            .await?;
        Ok(TaskExecutionState { task })
    }

    async fn transition(&self, input: TaskTransitionInput) -> Result<TaskExecutionState> {
        let task = self
            .transition_record(input.task, input.next, &input.reason)
            .await?;
        Ok(TaskExecutionState { task })
    }

    async fn apply_task_transition(
        &self,
        task: TaskRecord,
        next: TaskLifecycleState,
        reason: String,
    ) -> Result<TaskExecutionState> {
        let task = self.transition_record(task, next, &reason).await?;
        Ok(TaskExecutionState { task })
    }

    async fn apply_runtime_transition(
        &self,
        session_id: &zen_agent_domain::SessionId,
        task: TaskRecord,
        next: TaskLifecycleState,
        reason: String,
        mut next_sequence_no: i64,
    ) -> Result<RuntimeTaskTransitionOutcome> {
        let task = self
            .transition_record_and_runtime_event(
                session_id,
                task,
                next,
                &reason,
                &mut next_sequence_no,
            )
            .await?;
        Ok(RuntimeTaskTransitionOutcome {
            task,
            next_sequence_no,
        })
    }

    async fn mark_tool_requested(&self, task: TaskRecord) -> Result<TaskExecutionState> {
        self.apply_task_transition(
            task,
            TaskLifecycleState::WaitingTool,
            "tool requested".to_owned(),
        )
        .await
    }

    async fn mark_tool_requested_with_runtime_event(
        &self,
        session_id: &zen_agent_domain::SessionId,
        task: TaskRecord,
        next_sequence_no: i64,
    ) -> Result<RuntimeTaskTransitionOutcome> {
        self.apply_runtime_transition(
            session_id,
            task,
            TaskLifecycleState::WaitingTool,
            "tool requested".to_owned(),
            next_sequence_no,
        )
        .await
    }

    async fn mark_tool_failed(
        &self,
        session_id: &zen_agent_domain::SessionId,
        task: TaskRecord,
        reason: String,
        next_sequence_no: i64,
    ) -> Result<RuntimeTaskTransitionOutcome> {
        self.apply_runtime_transition(
            session_id,
            task,
            TaskLifecycleState::Failed,
            reason,
            next_sequence_no,
        )
        .await
    }

    async fn mark_task_failed(
        &self,
        task: TaskRecord,
        reason: String,
    ) -> Result<TaskExecutionState> {
        self.apply_task_transition(task, TaskLifecycleState::Failed, reason)
            .await
    }
}

#[async_trait]
impl ApprovalCommands for TaskService {
    async fn request_scoped_process_approval(
        &self,
        input: crate::app::core_types::ScopedProcessApprovalRequest,
    ) -> Result<PolicyToolApprovalOutcome> {
        let scoped = self
            .deps
            .scoped_approvals
            .as_ref()
            .ok_or_else(|| anyhow!("approval.scoped_authority_unavailable"))?;
        let projection = scoped
            .get_projection(&input.request_id)
            .await?
            .ok_or_else(|| anyhow!("approval request not found"))?;
        let event = scoped
            .approval_required_projection(&input.request_id)
            .await?
            .map(|event| {
                crate::app::scoped_approval_handoff::with_operator_shell_command(
                    event,
                    input.command.clone(),
                )
            })
            .ok_or_else(|| anyhow!("approval request not found"))?;
        anyhow::ensure!(
            projection.task_id == input.task.task_id.0.to_string()
                && event.session_id == input.session.session_id.0.to_string()
                && event.tool_call_id == input.tool_call_id,
            "approval.correlation.mismatch"
        );
        let mut next_sequence_no = input.sequence_start;
        self.deps
            .journal
            .append(
                &input.session.session_id,
                &mut next_sequence_no,
                RuntimeEventKind::ToolCallRequested,
                serde_json::to_string(&ToolCallRequestedPayload {
                    tool_call_id: input.tool_call_id,
                    task_id: input.task.task_id.0.to_string(),
                    turn_id: input.task.turn_id.clone(),
                    tool_name: input.tool_name,
                })?,
            )
            .await?;
        let _waiting = self
            .transition_record_and_runtime_event(
                &input.session.session_id,
                input.task,
                TaskLifecycleState::WaitingApproval,
                "scoped process approval requested",
                &mut next_sequence_no,
            )
            .await?;
        self.deps
            .journal
            .append(
                &input.session.session_id,
                &mut next_sequence_no,
                RuntimeEventKind::ApprovalRequired,
                serde_json::to_string(&event)?,
            )
            .await?;
        Ok(PolicyToolApprovalOutcome::WaitingApproval(projection))
    }

    async fn request_policy_tool_approval(
        &self,
        input: PolicyToolApprovalRequest,
    ) -> Result<PolicyToolApprovalOutcome> {
        let handoff = self
            .deps
            .policy_tool_approvals
            .as_ref()
            .ok_or_else(|| anyhow!("approval.policy_tool.authority_unavailable"))?;
        let admission = handoff.admit(input.clone()).await?;
        let mut next_sequence_no = input.sequence_start;
        self.deps
            .journal
            .append(
                &input.session.session_id,
                &mut next_sequence_no,
                RuntimeEventKind::ToolCallRequested,
                serde_json::to_string(&ToolCallRequestedPayload {
                    tool_call_id: admission.record.tool_call_id.clone(),
                    task_id: input.task.task_id.0.to_string(),
                    turn_id: input.task.turn_id.clone(),
                    tool_name: input.tool_name.clone(),
                })?,
            )
            .await?;
        let waiting_task = self
            .transition_record_and_runtime_event(
                &input.session.session_id,
                input.task,
                TaskLifecycleState::WaitingApproval,
                "approval requested by policy",
                &mut next_sequence_no,
            )
            .await?;
        let event = crate::app::scoped_approval_handoff::scoped_approval_required_projection(
            &admission.record,
        );
        self.deps
            .journal
            .append(
                &waiting_task.session_id,
                &mut next_sequence_no,
                RuntimeEventKind::ApprovalRequired,
                serde_json::to_string(&event)?,
            )
            .await?;
        Ok(PolicyToolApprovalOutcome::WaitingApproval(
            admission.snapshot,
        ))
    }
}

fn memory_archivist_output_json(run: &MemoryDepositionRunSummary) -> String {
    json!({
        "status": if run.degraded_count > 0 {
            "memory_archivist_degraded"
        } else {
            "memory_archivist_completed"
        },
        "run_id": run.run_id.0.to_string(),
        "proposed_count": run.proposed_count,
        "skipped_count": run.skipped_count,
        "degraded_count": run.degraded_count,
        "degraded_reason": run.degraded_reason.map(|reason| reason.as_str()),
        "duplicate_count": run.duplicate_count,
    })
    .to_string()
}

#[async_trait]
impl LearningTaskReader for TaskService {
    async fn get_learning_task(&self, task_id: &TaskId) -> Result<Option<TaskRecord>> {
        self.deps.tasks.get_task(task_id).await
    }
}

#[async_trait]
impl ChannelTaskReader for TaskService {
    async fn latest_channel_task_for_session(
        &self,
        session_id: &zen_agent_domain::SessionId,
    ) -> Result<Option<TaskRecord>> {
        self.deps
            .tasks
            .get_latest_task_for_session(session_id)
            .await
    }
}

async fn finish_bound_output_process_call(
    store: &dyn ToolCallStorePort,
    binding: &zen_agent_ports::PendingBrokeredOutputBinding,
) -> Result<zen_agent_domain::ToolCallRecord> {
    let mut call = store
        .get_tool_call(binding.process_tool_call_id())
        .await?
        .ok_or_else(|| anyhow!("approval.output.process_call_missing"))?;
    anyhow::ensure!(
        call.task_id == *binding.task_id()
            && call.session_id == *binding.session_id()
            && call.tool_name == "constrained.snapshot.test"
            && call.lifecycle_state == ToolCallLifecycleState::Running
            && call.output_json.is_some(),
        "approval.output.process_call_mismatch"
    );
    call.lifecycle_state = ToolCallLifecycleState::Succeeded;
    call.updated_at = OffsetDateTime::now_utc();
    store.update_tool_call(call).await
}

async fn fail_bound_output_process_call(
    store: &dyn ToolCallStorePort,
    binding: &zen_agent_ports::PendingBrokeredOutputBinding,
) -> Result<zen_agent_domain::ToolCallRecord> {
    let denied_output = tool_runtime_contract_output_json(
        ToolRuntimeContractKind::ApprovalDenied,
        "brokered output approval denied",
        "process output was not written to the workspace",
        String::new(),
        true,
    );
    let mut call = store
        .get_tool_call(binding.process_tool_call_id())
        .await?
        .ok_or_else(|| anyhow!("approval.output.process_call_missing"))?;
    anyhow::ensure!(
        call.task_id == *binding.task_id()
            && call.session_id == *binding.session_id()
            && call.tool_name == "constrained.snapshot.test"
            && ((call.lifecycle_state == ToolCallLifecycleState::Running
                && call.output_json.is_some())
                || (call.lifecycle_state == ToolCallLifecycleState::Failed
                    && call.output_json.as_deref() == Some(denied_output.as_str()))),
        "approval.output.process_call_mismatch"
    );
    if call.lifecycle_state == ToolCallLifecycleState::Failed {
        return Ok(call);
    }
    call.lifecycle_state = ToolCallLifecycleState::Failed;
    call.output_json = Some(denied_output);
    call.updated_at = OffsetDateTime::now_utc();
    store.update_tool_call(call).await
}

fn same_output_workspace_root(
    session_root: &std::path::Path,
    binding_root: &std::path::Path,
) -> bool {
    normalized_output_workspace_root(session_root) == normalized_output_workspace_root(binding_root)
}

fn normalized_output_workspace_root(path: &std::path::Path) -> String {
    let text = path.to_string_lossy();
    text.strip_prefix(r"\\?\")
        .unwrap_or(text.as_ref())
        .replace('\\', "/")
}

fn matching_shell_approval_command(
    events: &[RuntimeEventRecord],
    request_id: &str,
    task_id: &str,
    session_id: &zen_agent_domain::SessionId,
    turn_id: &str,
    tool_call_id: &str,
) -> Option<String> {
    events.iter().rev().find_map(|event| {
        if event.event_kind != RuntimeEventKind::ApprovalRequired || event.session_id != *session_id
        {
            return None;
        }
        let payload = serde_json::from_str::<ApprovalRequiredPayload>(&event.payload_json).ok()?;
        if payload.approval_request_id != request_id
            || payload.task_id != task_id
            || payload.session_id != session_id.0.to_string()
            || payload.turn_id != turn_id
            || payload.tool_call_id != tool_call_id
            || payload.requested_action != "native.shell.run"
        {
            return None;
        }
        payload.command.filter(|command| {
            !command.is_empty() && command.len() <= 4096 && !command.chars().any(char::is_control)
        })
    })
}

#[cfg(test)]
mod shell_approval_reconnect_tests {
    use super::*;
    use zen_agent_domain::{RuntimeEventId, SessionId};

    #[test]
    fn command_requires_matching_persisted_approval_event() {
        let session_id = SessionId(Uuid::new_v4());
        let event = RuntimeEventRecord {
            event_id: RuntimeEventId(Uuid::new_v4()),
            session_id: session_id.clone(),
            sequence_no: 3,
            event_kind: RuntimeEventKind::ApprovalRequired,
            payload_json: serde_json::json!({
                "approval_request_id": "request-1",
                "task_id": "task-1",
                "session_id": session_id.0.to_string(),
                "turn_id": "turn-1",
                "tool_call_id": "call-1",
                "requested_action": "native.shell.run",
                "reason": "sandbox.opaque_shell",
                "command": "python3 guess_number.py",
                "path": null,
                "workspace_root": null,
                "sandbox_profile_name": "docker",
                "estimated_tool_units": 0,
                "risk_reason": "sandbox.opaque_shell",
                "pattern_key": "",
                "operator_explanation": "native.shell.run"
            })
            .to_string(),
            recorded_at: OffsetDateTime::now_utc(),
        };
        let events = [event];
        assert_eq!(
            matching_shell_approval_command(
                &events,
                "request-1",
                "task-1",
                &session_id,
                "turn-1",
                "call-1"
            ),
            Some("python3 guess_number.py".to_owned())
        );
        assert_eq!(
            matching_shell_approval_command(
                &events,
                "request-2",
                "task-1",
                &session_id,
                "turn-1",
                "call-1"
            ),
            None
        );
    }
}

#[cfg(test)]
mod pending_output_process_tests {
    #[tokio::test]
    async fn shared_policy_authority_preserves_registered_process_continuation() -> Result<()> {
        use crate::app::policy_tool_approval_handoff::PolicyToolApprovalHandoff;
        use crate::app::scoped_approval_handoff::{
            tests::{input, plan},
            ScopedApprovalAdmission,
        };
        let directory = tempfile::tempdir()?;
        let url = format!("sqlite://{}", directory.path().join("runtime.db").display());
        let runtime = crate::RuntimeTestBuilder::sqlite()
            .with_database_url(url.clone())
            .with_workspace_root(directory.path().join("workspace"))
            .build()
            .await?;
        let store = SqliteRuntimeStateStore::connect(&url).await?;
        let ttl = ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
        let authority =
            Arc::new(SqliteApprovalAuthorityStore::connect_in_memory_for_test(ttl.clone()).await?);
        let handoff = Arc::new(ScopedApprovalHandoff::new(authority.clone(), ttl.clone()));
        let now = OffsetDateTime::now_utc();
        let exact = plan(
            zen_agent_domain::ExecutionIdentity::new(),
            ExecutionOrigin::LocalInteractive,
            BackendKind::Docker,
            '2',
            [RiskClass::ProcessExecute],
        );
        let session = store
            .create_session(SessionRecord {
                owner_id: zen_agent_domain::UserId::local_single_user(),
                project_id: None,
                repository_binding_id: None,
                repository_binding_version: None,
                base_sha: None,
                head_branch: None,
                session_id: SessionId(Uuid::parse_str(exact.session_id())?),
                workspace_id: exact.workspace_id().into(),
                authorization_root: "/workspace".into(),
                working_directory: "/workspace/src".into(),
                lifecycle_state: SessionLifecycleState::Idle,
                created_at: now,
                updated_at: now,
            })
            .await?;
        let admission = input(exact.clone(), now);
        let task = store
            .create_task(TaskRecord {
                task_id: TaskId(Uuid::parse_str(exact.task_id())?),
                session_id: session.session_id.clone(),
                turn_id: admission.turn_id.clone(),
                workspace_id: session.workspace_id.clone(),
                input_text: "tool:native.shell.run".into(),
                lifecycle_state: TaskLifecycleState::WaitingApproval,
                created_at: now,
                updated_at: now,
            })
            .await?;
        let ingress = admission.ingress.clone();
        let request_id = match handoff.admit(admission).await? {
            ScopedApprovalAdmission::Waiting(snapshot) => snapshot.request_id,
            _ => bail!("process must wait for approval"),
        };
        let turns = crate::session::cancellation::TurnCancellationRegistry::new(8);
        let context = turns.register(
            crate::session::cancellation::TurnKey {
                session_id: session.session_id.0.to_string(),
                turn_id: task.turn_id.clone(),
            },
            task.task_id.0.to_string(),
        )?;
        let mut service = runtime.app.architecture().task_service().clone();
        service.deps.scoped_approvals = Some(handoff);
        service.deps.policy_tool_approvals =
            Some(Arc::new(PolicyToolApprovalHandoff::new(authority, ttl)));
        let resolution = service
            .resolve_approval_response(
                ApprovalResponseResolutionInput {
                    approval_request_id: request_id,
                    decision: "approve".into(),
                    note: "approve process once".into(),
                    remember_for_profile: false,
                    requested_scope: Some(ApprovalScope::Once),
                    session_id: None,
                    turn_id: None,
                    tool_call_id: None,
                    request_id: None,
                    ingress,
                },
                Some(context),
            )
            .await?;
        let continuation = resolution
            .scoped_process_continuation
            .expect("registered process continuation");
        assert_eq!(
            continuation.plan().execution_plan_digest(),
            exact.execution_plan_digest()
        );
        assert!(resolution.policy_tool_action.is_none());
        Ok(())
    }

    #[tokio::test]
    async fn document_approval_uses_original_local_decision_without_reopening_completed_turn(
    ) -> anyhow::Result<()> {
        use crate::app::scoped_approval_handoff::{
            ScopedApprovalAdmission, ScopedApprovalHandoffInput,
        };
        use crate::sandbox_execution::tests::support::one_shot_fixture_for_operation;
        for decision in ["approve", "deny"] {
            let directory = tempfile::tempdir()?;
            let database = directory.path().join("runtime.db");
            let url = format!("sqlite://{}", database.to_string_lossy().replace('\\', "/"));
            let authority_path = directory.path().join("authority.db");
            migrate_approval_authority_v0200(&authority_path).await?;
            let ttl = ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
            let authority = Arc::new(
                SqliteApprovalAuthorityStore::connect_v0200_fenced(&authority_path, ttl.clone())
                    .await?,
            );
            let runtime = crate::RuntimeTestBuilder::sqlite()
                .with_database_url(url.clone())
                .with_workspace_root(directory.path().join("workspace"))
                .build()
                .await?;
            let state = SqliteRuntimeStateStore::connect(&url).await?;
            let f = one_shot_fixture_for_operation(
                zen_agent_domain::ProcessOperationKind::DocumentRender,
                tokio_util::sync::CancellationToken::new(),
            );
            let now = OffsetDateTime::now_utc();
            let plan = Arc::new(f.request.plan);
            let session = state
                .create_session(SessionRecord {
                    owner_id: zen_agent_domain::UserId::local_single_user(),
                    project_id: None,
                    repository_binding_id: None,
                    repository_binding_version: None,
                    base_sha: None,
                    head_branch: None,
                    session_id: SessionId(Uuid::parse_str(plan.session_id())?),
                    workspace_id: "fixture".into(),
                    authorization_root: "/workspace".into(),
                    working_directory: "/workspace".into(),
                    lifecycle_state: SessionLifecycleState::Idle,
                    created_at: now,
                    updated_at: now,
                })
                .await?;
            let task = state
                .create_task(TaskRecord {
                    task_id: TaskId(Uuid::parse_str(plan.task_id())?),
                    session_id: session.session_id.clone(),
                    turn_id: Uuid::new_v4().to_string(),
                    workspace_id: "fixture".into(),
                    input_text: "original report".into(),
                    lifecycle_state: TaskLifecycleState::Completed,
                    created_at: now,
                    updated_at: now,
                })
                .await?;
            let handoff = Arc::new(ScopedApprovalHandoff::new(authority.clone(), ttl));
            let admission = ScopedApprovalHandoffInput {
                ingress: crate::TrustedIngressContext::remote_http(),
                plan,
                exec: f.request.exec,
                staging: None,
                readonly_git: None,
                turn_id: task.turn_id.clone(),
                tool_call_id: Uuid::new_v4().to_string(),
                input_json: "{}".into(),
                completion_mode: "document_export".into(),
                sandbox_profile_name: "document".into(),
                estimated_tool_units: 0,
                reusable_candidate: None,
                reusable_coverage: None,
                now,
            };
            let request_id = match handoff.admit(admission.clone()).await? {
                ScopedApprovalAdmission::Waiting(s) => s.request_id,
                _ => bail!("must await approval"),
            };
            let replay = match handoff.admit(admission).await? {
                ScopedApprovalAdmission::Waiting(s) => s,
                _ => bail!("must still await approval"),
            };
            assert_eq!(request_id, replay.request_id);
            let pending = authority
                .get_scoped_request(&ScopedApprovalRequestId::parse(&request_id)?)
                .await?
                .unwrap();
            assert!(handoff
                .decide_with_scope(
                    &pending,
                    ApprovalDecision::Approve,
                    ApprovalScope::Once,
                    crate::TrustedIngressContext::remote_http(),
                    zen_agent_domain::SessionAuthorityRestriction::Restricted(
                        ExecutionOrigin::RemoteHttp
                    ),
                    "remote must not approve".into(),
                    now
                )
                .await
                .is_err());
            let mut service = runtime.app.architecture().task_service().clone();
            service.deps.scoped_approvals = Some(handoff);
            let resolution = service
                .resolve_approval_response(
                    ApprovalResponseResolutionInput {
                        approval_request_id: request_id.clone(),
                        decision: decision.into(),
                        note: "local once decision".into(),
                        remember_for_profile: false,
                        requested_scope: Some(ApprovalScope::Once),
                        session_id: None,
                        turn_id: None,
                        tool_call_id: None,
                        request_id: None,
                        ingress: crate::TrustedIngressContext::local_loopback_control_plane(
                            "127.0.0.1:50051".parse()?,
                            Some("127.0.0.1:50052".parse()?),
                        )?,
                    },
                    None,
                )
                .await?;
            assert!(resolution.scoped_process_continuation.is_none());
            assert!(resolution.policy_tool_action.is_none());
            let completed = service
                .complete_resolved_approval_without_tool_continuation(resolution)
                .await?;
            assert_eq!(completed.lifecycle_state, TaskLifecycleState::Completed);
            assert_eq!(
                state.get_task(&task.task_id).await?.unwrap().updated_at,
                task.updated_at
            );
            let approved = authority
                .get_scoped_request(&ScopedApprovalRequestId::parse(&request_id)?)
                .await?
                .unwrap();
            assert_eq!(approved.expires_at, now + time::Duration::seconds(600));
            assert_eq!(
                approved.effective_scope,
                (decision == "approve").then_some(ApprovalScope::Once)
            );
        }
        Ok(())
    }
    #[test]
    fn verbatim_windows_session_root_matches_brokered_display_path() {
        let session = std::path::Path::new(r"\\?\E:\taiyi-soft\zen-agent\target\m6");
        let binding = std::path::Path::new("E:/taiyi-soft/zen-agent/target/m6");
        assert!(super::same_output_workspace_root(session, binding));
        assert!(!super::same_output_workspace_root(
            session,
            std::path::Path::new("E:/other")
        ));
    }

    use super::*;
    use crate::sandbox_execution::{
        prepare_brokered_output_approval,
        tests::{
            output_broker::{fixture as output_fixture, OutputCall, ScriptedOutputBroker},
            support::ScriptedSandboxRuntime,
        },
        BrokeredOutputApprovalContext, EffectAdmissionGate,
    };
    use zen_agent_adapters::{
        migrate_approval_authority_v0200, SqliteApprovalAuthorityStore, SqliteRuntimeStateStore,
    };
    use zen_agent_domain::{
        ApprovalPresentationV1, ApprovalRequestLifecycle, ApprovalScope, ApprovalTtlPolicy,
        BackendKind, BrokeredOutputPreview, BrokeredOutputPreviewEntry, ExecutionOrigin, RiskClass,
        ScopedApprovalRequestId, ScopedApprovalRequestRecord, SecurityDigest, SessionId,
        SessionLifecycleState, SessionRecord, ToolCallId, ToolCallRecord,
        WorkspaceOutputApplyResult,
    };
    use zen_agent_ports::{ApprovalAuthorityStorePort, PendingBrokeredOutputBinding};

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum WritebackScenario {
        Normal,
        InterruptedAfterEffect,
        InterruptedAfterProcess,
        InterruptedAfterEvent,
        InterruptedAfterPlanned,
        InterruptedAfterPlannedTaskEvent,
        InterruptedAfterPlannedRow,
    }

    #[tokio::test]
    async fn approved_session_writeback_leaves_no_live_recovery_binding() -> Result<()> {
        approved_session_writeback_scenario(WritebackScenario::Normal).await
    }

    #[tokio::test]
    async fn interrupted_session_writeback_finishes_process_without_reapplying() -> Result<()> {
        approved_session_writeback_scenario(WritebackScenario::InterruptedAfterEffect).await
    }

    #[tokio::test]
    async fn interrupted_after_process_completion_emits_one_result_without_reapplying() -> Result<()>
    {
        approved_session_writeback_scenario(WritebackScenario::InterruptedAfterProcess).await
    }

    #[tokio::test]
    async fn interrupted_after_process_event_does_not_duplicate_result() -> Result<()> {
        approved_session_writeback_scenario(WritebackScenario::InterruptedAfterEvent).await
    }

    #[tokio::test]
    async fn interrupted_after_planned_task_transition_reaches_executing_once() -> Result<()> {
        approved_session_writeback_scenario(WritebackScenario::InterruptedAfterPlanned).await
    }

    #[tokio::test]
    async fn consumed_once_writeback_retries_approved_response_without_reapplying() -> Result<()> {
        approved_writeback_scenario(
            WritebackScenario::InterruptedAfterPlanned,
            ApprovalScope::Once,
        )
        .await
    }

    #[tokio::test]
    async fn interrupted_before_planned_runtime_event_repairs_the_missing_event() -> Result<()> {
        approved_session_writeback_scenario(WritebackScenario::InterruptedAfterPlannedTaskEvent)
            .await
    }

    #[tokio::test]
    async fn interrupted_before_planned_task_event_repairs_both_missing_events() -> Result<()> {
        approved_session_writeback_scenario(WritebackScenario::InterruptedAfterPlannedRow).await
    }

    async fn approved_session_writeback_scenario(scenario: WritebackScenario) -> Result<()> {
        approved_writeback_scenario(scenario, ApprovalScope::Session).await
    }

    async fn approved_writeback_scenario(
        scenario: WritebackScenario,
        scope: ApprovalScope,
    ) -> Result<()> {
        let directory = tempfile::tempdir()?;
        let runtime_path = directory.path().join("runtime.sqlite3");
        let runtime_url = format!(
            "sqlite://{}",
            runtime_path.to_string_lossy().replace('\\', "/")
        );
        let authority_path = directory.path().join("authority.db");
        migrate_approval_authority_v0200(&authority_path).await?;
        let ttl = ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
        let authority = Arc::new(
            SqliteApprovalAuthorityStore::connect_v0200_fenced(&authority_path, ttl.clone())
                .await?,
        );
        authority
            .verify_startup_audit_health(0, OffsetDateTime::now_utc())
            .await?;
        let runtime = crate::RuntimeTestBuilder::sqlite()
            .with_database_url(runtime_url.clone())
            .with_workspace_root(directory.path().join("workspace"))
            .build()
            .await?;
        let store = SqliteRuntimeStateStore::connect(&runtime_url).await?;
        let now = OffsetDateTime::now_utc();
        let session = store
            .create_session(SessionRecord {
                owner_id: zen_agent_domain::UserId::local_single_user(),
                project_id: None,
                repository_binding_id: None,
                repository_binding_version: None,
                base_sha: None,
                head_branch: None,
                session_id: SessionId(Uuid::new_v4()),
                workspace_id: "workspace-a".to_owned(),
                authorization_root: "/workspace".into(),
                working_directory: "/workspace".into(),
                lifecycle_state: SessionLifecycleState::Idle,
                created_at: now,
                updated_at: now,
            })
            .await?;
        let task = store
            .create_task(TaskRecord {
                task_id: TaskId(Uuid::new_v4()),
                session_id: session.session_id.clone(),
                turn_id: Uuid::new_v4().to_string(),
                workspace_id: session.workspace_id.clone(),
                input_text: "tool:constrained.snapshot.test".to_owned(),
                lifecycle_state: TaskLifecycleState::WaitingApproval,
                created_at: now,
                updated_at: now,
            })
            .await?;
        let call = store
            .create_tool_call(ToolCallRecord {
                tool_call_id: ToolCallId(Uuid::new_v4()),
                task_id: task.task_id.clone(),
                session_id: session.session_id.clone(),
                tool_name: "constrained.snapshot.test".to_owned(),
                input_json: "{}".to_owned(),
                lifecycle_state: ToolCallLifecycleState::Running,
                output_json: Some("{\"exit_code\":0}".to_owned()),
                created_at: now,
                updated_at: now,
            })
            .await?;
        let fixture = output_fixture();
        let preview = BrokeredOutputPreview::new(
            &fixture.candidate,
            vec![BrokeredOutputPreviewEntry::new(
                "result.txt".to_owned(),
                SecurityDigest::parse(format!("sha256:{}", "c".repeat(64)))?,
                64,
            )?],
        )?;
        let broker = ScriptedOutputBroker::new(vec![Ok(WorkspaceOutputApplyResult::new(vec![
            "result.txt".to_owned(),
        ])?)])
        .with_previews(vec![Ok(preview.clone()), Ok(preview)])
        .with_plans(vec![Ok(fixture.plan.clone()), Ok(fixture.plan.clone())]);
        let prepared = prepare_brokered_output_approval(
            broker.clone(),
            fixture.candidate,
            BrokeredOutputApprovalContext {
                workspace_id: session.workspace_id.clone(),
                workspace_root: session.authorization_root.clone(),
                session_id: session.session_id.0.to_string(),
                task_id: task.task_id.0.to_string(),
                origin: ExecutionOrigin::LocalInteractive,
                ttl_policy: ttl.clone(),
                expected_breaker_epoch: 0,
                cancellation: tokio_util::sync::CancellationToken::new(),
                now,
            },
        )
        .await
        .map_err(|error| anyhow!("test prepare: {error}"))?;
        let handoff = Arc::new(ScopedApprovalHandoff::new(authority.clone(), ttl.clone()));
        let ingress = crate::session::api::TrustedIngressContext::local_loopback_control_plane(
            "127.0.0.1:50051".parse()?,
            Some("127.0.0.1:50052".parse()?),
        )?;
        let request_id = match handoff
            .admit_brokered_output(
                crate::app::scoped_approval_handoff::ScopedOutputApprovalHandoffInput {
                    ingress: ingress.clone(),
                    prepared,
                    turn_id: task.turn_id.clone(),
                    tool_call_id: call.tool_call_id.0.to_string(),
                    provider_tool_call_id: Some("provider-p".to_owned()),
                    completion_mode: "model_turn_loop".to_owned(),
                    now,
                },
            )
            .await
            .map_err(|error| anyhow!("test admission: {error}"))?
        {
            crate::app::scoped_approval_handoff::ScopedOutputApprovalAdmission::Waiting(
                snapshot,
            ) => snapshot.request_id,
            _ => bail!("expected W approval"),
        };
        let request_id = ScopedApprovalRequestId::parse(&request_id)?;
        let pending = authority.get_scoped_request(&request_id).await?.unwrap();
        handoff
            .decide_with_scope(
                &pending,
                ApprovalDecision::Approve,
                scope,
                ingress,
                zen_agent_domain::SessionAuthorityRestriction::LocalCapable,
                "approve output".to_owned(),
                now + time::Duration::seconds(1),
            )
            .await
            .map_err(|error| anyhow!("test decision: {error}"))?;
        assert_eq!(
            authority
                .list_live_output_bindings(10, now + time::Duration::seconds(2))
                .await?
                .len(),
            1
        );
        let gate = Arc::new(EffectAdmissionGate::new());
        gate.mark_startup_complete_after_empty_recovery();
        let bridge = Arc::new(
            SandboxProcessBridge::new(
                authority.clone(),
                ScriptedSandboxRuntime::new(vec![], vec![], vec![], vec![]),
                gate,
            )
            .with_output_broker(broker.clone()),
        );
        let resolution = || ApprovalResponseResolution {
            document_export: false,
            turn_context: None,
            approval_request_id: request_id.to_string(),
            tool_call_id: call.tool_call_id.0.to_string(),
            request_id: Uuid::new_v4().to_string(),
            approval_source: zen_agent_domain::ApprovalSource::ExistingClient,
            approval_state: "APPROVED".to_owned(),
            effective_scope: scope,
            task: task.clone(),
            session_id: session.session_id.clone(),
            requested_action: "approve".to_owned(),
            resolution_note: String::new(),
            policy_tool_action: None,
            scoped_process_continuation: None,
            scoped_output_request_id: Some(request_id.clone()),
            next_sequence_no: 1,
        };
        if scenario == WritebackScenario::Normal {
            let mut service = runtime.app.architecture().task_service().clone();
            service.deps.scoped_approvals = Some(handoff.clone());
            service.deps.sandbox_process_bridge = Some(bridge.clone());
            service
                .continue_approved_brokered_output(&request_id, resolution())
                .await?;
            assert_eq!(broker.calls(), [OutputCall::Apply]);
            assert_eq!(
                store
                    .get_tool_call(&call.tool_call_id)
                    .await?
                    .unwrap()
                    .lifecycle_state,
                ToolCallLifecycleState::Succeeded
            );
            assert!(authority
                .list_live_output_bindings(10, now + time::Duration::seconds(2))
                .await?
                .is_empty());
            return Ok(());
        }
        assert!(matches!(
            authority
                .check_effect_admission(0, OffsetDateTime::now_utc())
                .await?,
            zen_agent_ports::EffectAdmissionOutcome::Admitted { .. }
        ));
        let approved = authority.get_scoped_request(&request_id).await?.unwrap();
        let binding = authority
            .get_pending_output_binding(&request_id)
            .await?
            .unwrap();
        let prepared = bridge
            .prepare_brokered_output_approval(
                binding.candidate().clone(),
                BrokeredOutputApprovalContext {
                    workspace_id: binding.workspace_id().to_owned(),
                    workspace_root: binding.workspace_root().to_path_buf(),
                    session_id: session.session_id.0.to_string(),
                    task_id: task.task_id.0.to_string(),
                    origin: approved.origin,
                    ttl_policy: ttl.clone(),
                    expected_breaker_epoch: 0,
                    cancellation: tokio_util::sync::CancellationToken::new(),
                    now: OffsetDateTime::now_utc(),
                },
            )
            .await?;
        let write_request = handoff
            .resume_brokered_output(&approved, prepared, OffsetDateTime::now_utc())
            .await?;
        bridge.apply_brokered_output(write_request).await?;
        assert_eq!(broker.calls(), [OutputCall::Apply]);
        if scope == ApprovalScope::Once {
            assert_eq!(
                authority
                    .get_scoped_request(&request_id)
                    .await?
                    .unwrap()
                    .state,
                ApprovalRequestLifecycle::Consumed
            );
        }
        if matches!(
            scenario,
            WritebackScenario::InterruptedAfterProcess
                | WritebackScenario::InterruptedAfterEvent
                | WritebackScenario::InterruptedAfterPlanned
                | WritebackScenario::InterruptedAfterPlannedTaskEvent
                | WritebackScenario::InterruptedAfterPlannedRow
        ) {
            finish_bound_output_process_call(&store, &binding).await?;
        }
        if matches!(
            scenario,
            WritebackScenario::InterruptedAfterEvent
                | WritebackScenario::InterruptedAfterPlanned
                | WritebackScenario::InterruptedAfterPlannedTaskEvent
                | WritebackScenario::InterruptedAfterPlannedRow
        ) {
            let mut sequence_no = 1;
            runtime
                .app
                .architecture()
                .task_service()
                .deps
                .journal
                .append(
                    &session.session_id,
                    &mut sequence_no,
                    RuntimeEventKind::ToolCallCompleted,
                    serde_json::to_string(&ToolCallCompletedPayload {
                        tool_call_id: call.tool_call_id.0.to_string(),
                        task_id: task.task_id.0.to_string(),
                        turn_id: task.turn_id.clone(),
                        tool_name: call.tool_name.clone(),
                        outcome: ToolCallLifecycleState::Succeeded.as_str().to_owned(),
                        output_projection_json: Some(tool_event_output_projection(
                            call.output_json.as_deref().unwrap(),
                        )),
                        output_json: call.output_json.clone().unwrap(),
                    })?,
                )
                .await?;
        }
        if scenario == WritebackScenario::InterruptedAfterPlanned {
            let mut sequence_no = 2;
            runtime
                .app
                .architecture()
                .task_service()
                .transition_record_and_runtime_event(
                    &session.session_id,
                    task.clone(),
                    TaskLifecycleState::Planned,
                    "brokered output approved",
                    &mut sequence_no,
                )
                .await?;
        }
        if scenario == WritebackScenario::InterruptedAfterPlannedTaskEvent {
            runtime
                .app
                .architecture()
                .task_service()
                .transition_record(
                    task.clone(),
                    TaskLifecycleState::Planned,
                    "brokered output approved",
                )
                .await?;
        }
        if scenario == WritebackScenario::InterruptedAfterPlannedRow {
            let mut interrupted = task.clone();
            interrupted.lifecycle_state = TaskLifecycleState::Planned;
            interrupted.updated_at = OffsetDateTime::now_utc();
            store.update_task(interrupted).await?;
        }
        assert_eq!(
            store
                .get_tool_call(&call.tool_call_id)
                .await?
                .unwrap()
                .lifecycle_state,
            if matches!(
                scenario,
                WritebackScenario::InterruptedAfterProcess
                    | WritebackScenario::InterruptedAfterEvent
                    | WritebackScenario::InterruptedAfterPlanned
                    | WritebackScenario::InterruptedAfterPlannedTaskEvent
                    | WritebackScenario::InterruptedAfterPlannedRow
            ) {
                ToolCallLifecycleState::Succeeded
            } else {
                ToolCallLifecycleState::Running
            }
        );
        assert_eq!(
            store
                .get_task(&task.task_id)
                .await?
                .unwrap()
                .lifecycle_state,
            if matches!(
                scenario,
                WritebackScenario::InterruptedAfterPlanned
                    | WritebackScenario::InterruptedAfterPlannedTaskEvent
                    | WritebackScenario::InterruptedAfterPlannedRow
            ) {
                TaskLifecycleState::Planned
            } else {
                TaskLifecycleState::WaitingApproval
            }
        );
        drop(bridge);
        drop(handoff);
        drop(runtime);
        drop(authority);
        drop(store);

        let reopened = Arc::new(
            SqliteApprovalAuthorityStore::connect_v0200_fenced(&authority_path, ttl.clone())
                .await?,
        );
        assert!(reopened
            .list_live_output_bindings(10, now + time::Duration::seconds(2))
            .await?
            .is_empty());
        reopened
            .verify_startup_audit_health(0, OffsetDateTime::now_utc())
            .await?;
        let restarted = crate::RuntimeTestBuilder::sqlite()
            .with_database_url(runtime_url.clone())
            .with_workspace_root(directory.path().join("workspace"))
            .build()
            .await?;
        let reopened_store = SqliteRuntimeStateStore::connect(&runtime_url).await?;
        let gate = Arc::new(EffectAdmissionGate::new());
        gate.mark_startup_complete_after_empty_recovery();
        let resumed_bridge = Arc::new(
            SandboxProcessBridge::new(
                reopened.clone(),
                ScriptedSandboxRuntime::new(vec![], vec![], vec![], vec![]),
                gate,
            )
            .with_output_broker(broker.clone()),
        );
        let mut service = restarted.app.architecture().task_service().clone();
        service.deps.scoped_approvals =
            Some(Arc::new(ScopedApprovalHandoff::new(reopened.clone(), ttl)));
        service.deps.sandbox_process_bridge = Some(resumed_bridge);
        let retry = if scenario == WritebackScenario::InterruptedAfterPlanned {
            let (bound_session, bound_turn, recoverable_task) = service
                .approval_turn_binding(&request_id.to_string())
                .await?;
            assert_eq!(bound_session, session.session_id);
            assert_eq!(bound_turn, task.turn_id);
            assert_eq!(recoverable_task, Some(task.task_id.clone()));
            let turns = crate::session::cancellation::TurnCancellationRegistry::new(8);
            let turn_context = turns.register(
                crate::session::cancellation::TurnKey {
                    session_id: session.session_id.0.to_string(),
                    turn_id: task.turn_id.clone(),
                },
                task.task_id.0.to_string(),
            )?;
            let ingress = crate::session::api::TrustedIngressContext::local_loopback_control_plane(
                "127.0.0.1:50051".parse()?,
                Some("127.0.0.1:50052".parse()?),
            )?;
            service
                .resolve_approval_response(
                    ApprovalResponseResolutionInput {
                        approval_request_id: request_id.to_string(),
                        decision: "approve".to_owned(),
                        note: "retry approved output".to_owned(),
                        remember_for_profile: false,
                        requested_scope: Some(scope),
                        session_id: None,
                        turn_id: None,
                        tool_call_id: None,
                        request_id: None,
                        ingress,
                    },
                    Some(turn_context),
                )
                .await?
        } else {
            let mut retry = resolution();
            retry.task = reopened_store.get_task(&task.task_id).await?.unwrap();
            retry
        };
        assert_eq!(retry.approval_state, "APPROVED");
        service
            .continue_approved_brokered_output(&request_id, retry)
            .await
            .map_err(|error| anyhow!("test continuation: {error}"))?;
        assert_eq!(broker.calls(), [OutputCall::Apply]);
        assert_eq!(
            reopened_store
                .get_tool_call(&call.tool_call_id)
                .await?
                .unwrap()
                .lifecycle_state,
            ToolCallLifecycleState::Succeeded
        );
        assert_eq!(
            reopened_store
                .get_task(&task.task_id)
                .await?
                .unwrap()
                .lifecycle_state,
            TaskLifecycleState::Executing
        );
        assert_eq!(
            reopened
                .get_scoped_request(&request_id)
                .await?
                .unwrap()
                .state,
            if scope == ApprovalScope::Once {
                ApprovalRequestLifecycle::Consumed
            } else {
                ApprovalRequestLifecycle::Approved
            }
        );
        assert!(reopened
            .get_pending_output_binding(&request_id)
            .await?
            .is_some());
        let events = restarted
            .app
            .session()
            .list_runtime_events_after(session.session_id.0.to_string(), 0)
            .await?;
        assert_eq!(
            events
                .iter()
                .filter(|event| event.event_kind == "ToolCallCompleted")
                .count(),
            1
        );
        assert_eq!(
            events
                .iter()
                .filter(|event| event.event_kind == "TaskStateChanged")
                .count(),
            2
        );
        assert_eq!(
            reopened_store
                .list_task_events(&task.task_id)
                .await?
                .iter()
                .filter(|event| event.event_kind == TaskEventKind::TaskTransitioned)
                .count(),
            2
        );
        Ok(())
    }

    #[tokio::test]
    async fn write_approval_finishes_only_its_bound_running_process_call() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let database = directory.path().join("process-calls.sqlite3");
        let url = format!("sqlite://{}", database.to_string_lossy().replace('\\', "/"));
        let store = SqliteRuntimeStateStore::connect(&url).await?;
        let now = OffsetDateTime::now_utc();
        let session = store
            .create_session(SessionRecord {
                owner_id: zen_agent_domain::UserId::local_single_user(),
                project_id: None,
                repository_binding_id: None,
                repository_binding_version: None,
                base_sha: None,
                head_branch: None,
                session_id: SessionId(Uuid::new_v4()),
                workspace_id: "workspace-output".to_owned(),
                authorization_root: directory.path().to_path_buf(),
                working_directory: directory.path().to_path_buf(),
                lifecycle_state: SessionLifecycleState::Idle,
                created_at: now,
                updated_at: now,
            })
            .await?;
        let task = store
            .create_task(TaskRecord {
                task_id: TaskId(Uuid::new_v4()),
                session_id: session.session_id.clone(),
                turn_id: Uuid::new_v4().to_string(),
                workspace_id: session.workspace_id.clone(),
                input_text: "tool:constrained.snapshot.test".to_owned(),
                lifecycle_state: TaskLifecycleState::WaitingApproval,
                created_at: now,
                updated_at: now,
            })
            .await?;
        let call = store
            .create_tool_call(ToolCallRecord {
                tool_call_id: ToolCallId(Uuid::new_v4()),
                task_id: task.task_id.clone(),
                session_id: session.session_id.clone(),
                tool_name: "constrained.snapshot.test".to_owned(),
                input_json: "{}".to_owned(),
                lifecycle_state: ToolCallLifecycleState::Running,
                output_json: Some("{\"exit_code\":0}".to_owned()),
                created_at: now,
                updated_at: now,
            })
            .await?;
        let binding = PendingBrokeredOutputBinding::new(
            ScopedApprovalRequestId::new(),
            crate::sandbox_execution::tests::output_broker::fixture().candidate,
            session.workspace_id,
            directory.path().to_path_buf(),
            session.session_id,
            task.task_id,
            call.tool_call_id.clone(),
            Some("provider-p".to_owned()),
            "model_turn_loop".to_owned(),
            now + time::Duration::minutes(5),
        )?;

        let finished = finish_bound_output_process_call(&store, &binding).await?;
        assert_eq!(finished.lifecycle_state, ToolCallLifecycleState::Succeeded);
        assert_eq!(finished.output_json.as_deref(), Some("{\"exit_code\":0}"));
        assert!(finish_bound_output_process_call(&store, &binding)
            .await
            .is_err());
        let denied_call = store
            .create_tool_call(ToolCallRecord {
                tool_call_id: ToolCallId(Uuid::new_v4()),
                task_id: binding.task_id().clone(),
                session_id: binding.session_id().clone(),
                tool_name: "constrained.snapshot.test".to_owned(),
                input_json: "{}".to_owned(),
                lifecycle_state: ToolCallLifecycleState::Running,
                output_json: Some("{\"exit_code\":0}".to_owned()),
                created_at: now,
                updated_at: now,
            })
            .await?;
        let denied_binding = PendingBrokeredOutputBinding::new(
            ScopedApprovalRequestId::new(),
            crate::sandbox_execution::tests::output_broker::fixture().candidate,
            "workspace-output".to_owned(),
            directory.path().to_path_buf(),
            binding.session_id().clone(),
            binding.task_id().clone(),
            denied_call.tool_call_id,
            Some("provider-p-denied".to_owned()),
            "model_turn_loop".to_owned(),
            now + time::Duration::minutes(5),
        )?;
        let failed = fail_bound_output_process_call(&store, &denied_binding).await?;
        assert_eq!(failed.lifecycle_state, ToolCallLifecycleState::Failed);
        assert_eq!(
            fail_bound_output_process_call(&store, &denied_binding)
                .await?
                .lifecycle_state,
            ToolCallLifecycleState::Failed
        );
        Ok(())
    }

    #[tokio::test]
    async fn expired_write_approval_retries_after_restart_and_retires_binding() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let runtime_path = directory.path().join("runtime.sqlite3");
        let runtime_url = format!(
            "sqlite://{}",
            runtime_path.to_string_lossy().replace('\\', "/")
        );
        let workspace_root = directory.path().join("workspace");
        let authority_path = directory.path().join("authority.db");
        migrate_approval_authority_v0200(&authority_path).await?;
        let ttl = ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
        let authority = Arc::new(
            SqliteApprovalAuthorityStore::connect_v0200_fenced(&authority_path, ttl.clone())
                .await?,
        );
        let first_runtime = crate::RuntimeTestBuilder::sqlite()
            .with_database_url(runtime_url.clone())
            .with_workspace_root(workspace_root.clone())
            .build()
            .await?;
        let session_id = SessionId(Uuid::parse_str(
            &first_runtime
                .app
                .session()
                .start_session()
                .await?
                .session_id,
        )?);
        let store = SqliteRuntimeStateStore::connect(&runtime_url).await?;
        let session = store.get_session(&session_id).await?.expect("session");
        let now = OffsetDateTime::now_utc();
        let task = store
            .create_task(TaskRecord {
                task_id: TaskId(Uuid::new_v4()),
                session_id: session_id.clone(),
                turn_id: Uuid::new_v4().to_string(),
                workspace_id: session.workspace_id.clone(),
                input_text: "tool:constrained.snapshot.test".to_owned(),
                lifecycle_state: TaskLifecycleState::WaitingApproval,
                created_at: now,
                updated_at: now,
            })
            .await?;
        let call = store
            .create_tool_call(ToolCallRecord {
                tool_call_id: ToolCallId(Uuid::new_v4()),
                task_id: task.task_id.clone(),
                session_id: session_id.clone(),
                tool_name: "constrained.snapshot.test".to_owned(),
                input_json: "{}".to_owned(),
                lifecycle_state: ToolCallLifecycleState::Running,
                output_json: Some("{\"exit_code\":0}".to_owned()),
                created_at: now,
                updated_at: now,
            })
            .await?;
        let candidate = crate::sandbox_execution::tests::output_broker::fixture().candidate;
        let request_id = ScopedApprovalRequestId::new();
        let created_at = now - time::Duration::minutes(11);
        let expires_at = created_at + time::Duration::minutes(10);
        let digest = SecurityDigest::parse(format!("sha256:{}", "a".repeat(64)))?;
        let request = ScopedApprovalRequestRecord {
            request_id: request_id.clone(),
            requested_execution_id: candidate.source_execution_id().clone(),
            task_id: task.task_id.clone(),
            session_id: session_id.clone(),
            turn_id: task.turn_id.clone(),
            tool_call_id: Uuid::new_v4().to_string(),
            origin: ExecutionOrigin::LocalInteractive,
            operator_routing_identity: "local-user".to_owned(),
            tool_name: crate::sandbox_execution::BROKERED_OUTPUT_TOOL_NAME.to_owned(),
            tool_descriptor_digest: digest.clone(),
            risk_classes: [RiskClass::WorkspaceWrite].into_iter().collect(),
            reason_codes: ["approval.workspace_write".to_owned()]
                .into_iter()
                .collect(),
            summary: ApprovalPresentationV1::from_exact_binding(
                "brokered.output.apply",
                &digest,
                None,
            )?,
            backend: BackendKind::BrokeredInProcess,
            execution_plan_digest: digest,
            candidate_grant_scope_digest: None,
            candidate_grant_scope_json: None,
            requested_scope: ApprovalScope::Once,
            legal_scopes: [ApprovalScope::Once].into_iter().collect(),
            effective_scope: None,
            policy_revision: crate::sandbox_execution::BROKERED_OUTPUT_POLICY_REVISION.to_owned(),
            state: ApprovalRequestLifecycle::Pending,
            expires_at,
            decision_actor: None,
            decision_note: None,
            created_at,
            updated_at: created_at,
        };
        let binding = PendingBrokeredOutputBinding::new(
            request_id.clone(),
            candidate,
            session.workspace_id.clone(),
            session.authorization_root.clone(),
            session_id.clone(),
            task.task_id.clone(),
            call.tool_call_id.clone(),
            Some("provider-p".to_owned()),
            "model_turn_loop".to_owned(),
            expires_at,
        )?;
        authority
            .create_scoped_output_request(request, binding)
            .await?;

        let mut interrupted = first_runtime.app.architecture().task_service().clone();
        interrupted.deps.scoped_approvals = Some(Arc::new(ScopedApprovalHandoff::new(
            authority.clone(),
            ttl.clone(),
        )));
        let first = interrupted
            .expire_pending_approvals(ExpirePendingApprovalsInput { now, limit: 10 })
            .await?;
        assert_eq!(first.expired_count, 1);
        assert_eq!(first.failed_count, 1);
        assert_eq!(
            store
                .get_task(&task.task_id)
                .await?
                .unwrap()
                .lifecycle_state,
            TaskLifecycleState::WaitingApproval
        );
        assert_eq!(
            store
                .get_tool_call(&call.tool_call_id)
                .await?
                .unwrap()
                .lifecycle_state,
            ToolCallLifecycleState::Running
        );
        assert_eq!(
            authority
                .get_scoped_request(&request_id)
                .await?
                .unwrap()
                .state,
            ApprovalRequestLifecycle::Expired
        );
        assert!(authority
            .get_pending_output_binding(&request_id)
            .await?
            .is_some());
        drop(interrupted);
        drop(first_runtime);

        let second_runtime = crate::RuntimeTestBuilder::sqlite()
            .with_database_url(runtime_url.clone())
            .with_workspace_root(workspace_root)
            .build()
            .await?;
        let reopened = Arc::new(
            SqliteApprovalAuthorityStore::connect_v0200_fenced(&authority_path, ttl.clone())
                .await?,
        );
        let gate = Arc::new(EffectAdmissionGate::new());
        gate.mark_startup_complete_after_empty_recovery();
        let broker = ScriptedOutputBroker::new(Vec::new());
        let bridge = Arc::new(
            SandboxProcessBridge::new(
                reopened.clone(),
                ScriptedSandboxRuntime::new(vec![], vec![], vec![], vec![]),
                gate,
            )
            .with_output_broker(broker.clone()),
        );
        let mut resumed = second_runtime.app.architecture().task_service().clone();
        resumed.deps.scoped_approvals =
            Some(Arc::new(ScopedApprovalHandoff::new(reopened.clone(), ttl)));
        resumed.deps.sandbox_process_bridge = Some(bridge);
        let second = resumed
            .expire_pending_approvals(ExpirePendingApprovalsInput { now, limit: 10 })
            .await?;
        assert_eq!(second.completed_count, 1);
        assert_eq!(second.failed_count, 0);
        assert_eq!(broker.calls(), [OutputCall::Discard]);
        assert_eq!(
            store
                .get_task(&task.task_id)
                .await?
                .unwrap()
                .lifecycle_state,
            TaskLifecycleState::Canceled
        );
        assert_eq!(
            store
                .get_tool_call(&call.tool_call_id)
                .await?
                .unwrap()
                .lifecycle_state,
            ToolCallLifecycleState::Failed
        );
        assert!(reopened
            .get_pending_output_binding(&request_id)
            .await?
            .is_none());
        let events = second_runtime
            .app
            .session()
            .list_runtime_events_after(session_id.0.to_string(), 0)
            .await?;
        assert_eq!(
            events
                .iter()
                .filter(|event| event.event_kind == "ApprovalResolved")
                .count(),
            1
        );
        assert_eq!(
            events
                .iter()
                .filter(|event| event.event_kind == "ToolCallCompleted")
                .count(),
            1
        );
        let third = resumed
            .expire_pending_approvals(ExpirePendingApprovalsInput { now, limit: 10 })
            .await?;
        assert_eq!(third.expired_count, 0);
        assert_eq!(third.completed_count, 0);
        assert_eq!(third.failed_count, 0);
        assert_eq!(broker.calls(), [OutputCall::Discard]);
        assert_eq!(
            second_runtime
                .app
                .session()
                .list_runtime_events_after(session_id.0.to_string(), 0)
                .await?
                .len(),
            events.len(),
        );
        Ok(())
    }

    #[tokio::test]
    async fn public_write_approval_applies_once_and_resumes_model_turn_loop() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let runtime_path = directory.path().join("runtime.sqlite3");
        let runtime_url = format!(
            "sqlite://{}",
            runtime_path.to_string_lossy().replace('\\', "/")
        );
        let workspace_root = directory.path().join("workspace");
        let authority_path = directory.path().join("authority.db");
        migrate_approval_authority_v0200(&authority_path).await?;
        let ttl = ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
        let authority = Arc::new(
            SqliteApprovalAuthorityStore::connect_v0200_fenced(&authority_path, ttl.clone())
                .await?,
        );
        authority
            .verify_startup_audit_health(0, OffsetDateTime::now_utc())
            .await?;
        let fixture = output_fixture();
        let preview = BrokeredOutputPreview::new(
            &fixture.candidate,
            vec![BrokeredOutputPreviewEntry::new(
                "result.txt".to_owned(),
                SecurityDigest::parse(format!("sha256:{}", "c".repeat(64)))?,
                64,
            )?],
        )?;
        let broker = ScriptedOutputBroker::new(vec![Ok(WorkspaceOutputApplyResult::new(vec![
            "result.txt".to_owned(),
        ])?)])
        .with_previews(vec![Ok(preview.clone()), Ok(preview)])
        .with_plans(vec![Ok(fixture.plan.clone()), Ok(fixture.plan.clone())]);
        let gate = Arc::new(EffectAdmissionGate::new());
        gate.mark_startup_complete_after_empty_recovery();
        let bridge = Arc::new(
            SandboxProcessBridge::new(
                authority.clone(),
                ScriptedSandboxRuntime::new(vec![], vec![], vec![], vec![]),
                gate,
            )
            .with_output_broker(broker.clone()),
        );
        let handoff = Arc::new(ScopedApprovalHandoff::new(authority.clone(), ttl.clone()));
        let runtime = crate::RuntimeBuilder::sqlite_defaults()
            .with_database_url(runtime_url.clone())
            .with_workspace_root(workspace_root.clone())
            .with_scoped_approval_handoff_for_test(handoff.clone())
            .with_sandbox_process_bridge_for_test(bridge)
            .build()
            .await?;
        let store = SqliteRuntimeStateStore::connect(&runtime_url).await?;
        let now = OffsetDateTime::now_utc();
        let session = store
            .create_session(SessionRecord {
                owner_id: zen_agent_domain::UserId::local_single_user(),
                project_id: None,
                repository_binding_id: None,
                repository_binding_version: None,
                base_sha: None,
                head_branch: None,
                session_id: SessionId(Uuid::new_v4()),
                workspace_id: "workspace-a".to_owned(),
                authorization_root: "/workspace".into(),
                working_directory: "/workspace".into(),
                lifecycle_state: SessionLifecycleState::Idle,
                created_at: now,
                updated_at: now,
            })
            .await?;
        let task = store
            .create_task(TaskRecord {
                task_id: TaskId(Uuid::new_v4()),
                session_id: session.session_id.clone(),
                turn_id: Uuid::new_v4().to_string(),
                workspace_id: session.workspace_id.clone(),
                input_text: "tool:constrained.snapshot.test".to_owned(),
                lifecycle_state: TaskLifecycleState::WaitingApproval,
                created_at: now,
                updated_at: now,
            })
            .await?;
        let call = store
            .create_tool_call(ToolCallRecord {
                tool_call_id: ToolCallId(Uuid::new_v4()),
                task_id: task.task_id.clone(),
                session_id: session.session_id.clone(),
                tool_name: "constrained.snapshot.test".to_owned(),
                input_json: "{}".to_owned(),
                lifecycle_state: ToolCallLifecycleState::Running,
                output_json: Some("{\"exit_code\":0}".to_owned()),
                created_at: now,
                updated_at: now,
            })
            .await?;
        let prepared = prepare_brokered_output_approval(
            broker.clone(),
            fixture.candidate,
            BrokeredOutputApprovalContext {
                workspace_id: session.workspace_id.clone(),
                workspace_root: session.authorization_root.clone(),
                session_id: session.session_id.0.to_string(),
                task_id: task.task_id.0.to_string(),
                origin: ExecutionOrigin::LocalInteractive,
                ttl_policy: ttl.clone(),
                expected_breaker_epoch: 0,
                cancellation: tokio_util::sync::CancellationToken::new(),
                now,
            },
        )
        .await
        .map_err(|error| anyhow!("test prepare: {error}"))?;
        let ingress = crate::session::api::TrustedIngressContext::local_loopback_control_plane(
            "127.0.0.1:50051".parse()?,
            Some("127.0.0.1:50052".parse()?),
        )?;
        let request_id = match handoff
            .admit_brokered_output(
                crate::app::scoped_approval_handoff::ScopedOutputApprovalHandoffInput {
                    ingress: ingress.clone(),
                    prepared,
                    turn_id: task.turn_id.clone(),
                    tool_call_id: call.tool_call_id.0.to_string(),
                    provider_tool_call_id: Some("provider-p".to_owned()),
                    completion_mode: "model_turn_loop".to_owned(),
                    now,
                },
            )
            .await
            .map_err(|error| anyhow!("test admission: {error}"))?
        {
            crate::app::scoped_approval_handoff::ScopedOutputApprovalAdmission::Waiting(
                snapshot,
            ) => snapshot.request_id,
            _ => bail!("expected W approval"),
        };
        let result = runtime
            .task()
            .respond_approval_from_ingress(
                request_id.clone(),
                "approve".to_owned(),
                "approve output".to_owned(),
                crate::RespondApprovalOptions {
                    requested_scope: Some(ApprovalScope::Session),
                    ..crate::RespondApprovalOptions::default()
                },
                ingress,
            )
            .await?;
        assert_eq!(result.approval_state, "APPROVED");
        assert_eq!(result.task_id, task.task_id.0.to_string());
        assert_eq!(result.task_lifecycle_state, "COMPLETED");
        assert_eq!(broker.calls(), [OutputCall::Apply]);
        assert_eq!(
            store
                .get_tool_call(&call.tool_call_id)
                .await?
                .unwrap()
                .lifecycle_state,
            ToolCallLifecycleState::Succeeded
        );
        let events = runtime
            .session()
            .list_runtime_events_after(session.session_id.0.to_string(), 0)
            .await?;
        assert!(
            events
                .iter()
                .any(|event| event.event_kind == "ModelCallStarted"),
            "W approval must resume the model turn loop, not the stub tool completion"
        );
        assert!(events
            .iter()
            .all(|event| { !event.payload_json.contains("stub-tool:") }));
        assert!(authority
            .list_live_output_bindings(10, now + time::Duration::seconds(2))
            .await?
            .is_empty());
        Ok(())
    }
}

#[cfg(test)]
mod m0_review_recovery_tests {
    use super::*;
    use zen_agent_adapters::SqliteRuntimeStateStore;

    #[tokio::test]
    async fn m0_review_distinct_model_calls_have_independent_requests() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let url = format!("sqlite://{}", dir.path().join("runtime.db").display());
        let app = crate::RuntimeBuilder::sqlite_defaults()
            .with_database_url(url.clone())
            .with_workspace_root(dir.path().join("workspace"))
            .build()
            .await?;
        let started = app.session().start_session().await?;
        let pending = app
            .session()
            .submit_prompt(started.session_id.clone(), "approval:test".into())
            .await?;
        let store = SqliteRuntimeStateStore::connect_v0200_fenced(
            &dir.path().join("runtime.db"),
            zen_agent_domain::ApprovalTtlPolicy::new(600, 28_800, 86_400)?,
        )
        .await?;
        let mut input = PolicyToolApprovalRequest {
            session: store
                .get_session(&zen_agent_domain::SessionId(Uuid::parse_str(
                    &started.session_id,
                )?))
                .await?
                .unwrap(),
            task: store
                .get_task(&TaskId(Uuid::parse_str(&pending.task_id)?))
                .await?
                .unwrap(),
            ingress: crate::TrustedIngressContext::local_loopback_control_plane(
                "127.0.0.1:50051".parse()?,
                Some("127.0.0.1:50052".parse()?),
            )?,
            tool_name: "native.fs.write".into(),
            input_json: r#"{"path":"note.txt","content":"same"}"#.into(),
            provider_tool_call_id: Some("call-1".into()),
            policy_decision: zen_agent_domain::PolicyDecision {
                tool_name: "native.fs.write".into(),
                outcome: zen_agent_domain::PolicyDecisionOutcome::RequireApproval,
                reason: "review".into(),
                sandbox_profile_name: "WORKSPACE_WRITE".into(),
                estimated_tool_units: 1,
                risk_reason: None,
                approval_pattern_key: None,
            },
            sequence_start: 1,
            completion_mode: "model_turn_loop".into(),
            approval_source: zen_agent_domain::ApprovalSource::ExistingClient,
            web_approval_binding: None,
            mcp_approval_binding_digest: None,
            mcp_preview_summary_json: None,
            mcp_input_digest: None,
            mcp_approval_expires_at: None,
        };
        let policy = app
            .architecture()
            .task_service()
            .deps
            .policy_tool_approvals
            .as_ref()
            .unwrap();
        let first = policy.admit(input.clone()).await?.record;
        let retried = policy.admit(input.clone()).await?.record;
        assert_eq!(first.request_id, retried.request_id);
        input.provider_tool_call_id = Some("call-2".into());
        let second = policy.admit(input).await?.record;
        assert_ne!(first.tool_call_id, second.tool_call_id);
        assert_ne!(first.request_id, second.request_id);
        Ok(())
    }

    #[tokio::test]
    async fn m0_review_pending_policy_can_resume_after_restart() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let url = format!("sqlite://{}", dir.path().join("runtime.db").display());
        let build = || {
            crate::RuntimeBuilder::sqlite_defaults()
                .with_database_url(url.clone())
                .with_workspace_root(dir.path().join("workspace"))
        };
        let app = build().build().await?;
        let session = app.session().start_session().await?;
        let pending = app
            .session()
            .submit_prompt(
                session.session_id,
                r#"tool:native.fs.write {"path":"note.txt","content":"approved"}"#.into(),
            )
            .await?;
        let id = pending.approval_request_id.unwrap();
        drop(app);
        let restarted = build().build().await?;
        restarted
            .task()
            .respond_approval(id, "approve".into(), "once".into())
            .await?;
        assert_eq!(
            std::fs::read_to_string(dir.path().join("workspace/note.txt"))?,
            "approved"
        );
        Ok(())
    }

    #[tokio::test]
    async fn m0_review_recovery_drains_batches_and_finishes_interrupted_task() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let url = format!("sqlite://{}", dir.path().join("runtime.db").display());
        let app = crate::RuntimeBuilder::sqlite_defaults()
            .with_database_url(url.clone())
            .with_workspace_root(dir.path().join("workspace"))
            .build()
            .await?;
        let service = app.architecture().task_service();
        let policy = service.deps.policy_tool_approvals.as_ref().unwrap();
        let store = SqliteRuntimeStateStore::connect_v0200_fenced(
            &dir.path().join("runtime.db"),
            zen_agent_domain::ApprovalTtlPolicy::new(600, 28_800, 86_400)?,
        )
        .await?;
        let mut tasks = Vec::new();
        for index in 0..3 {
            let session = app.session().start_session().await?;
            let pending = app
                .session()
                .submit_prompt(
                    session.session_id,
                    r#"tool:native.fs.write {"path":"note.txt","content":"blocked"}"#.into(),
                )
                .await?;
            let id = zen_agent_domain::ScopedApprovalRequestId::parse(
                &pending.approval_request_id.unwrap(),
            )?;
            let record = policy.get_request(&id).await?.unwrap();
            let now = OffsetDateTime::now_utc();
            let resolved = match policy
                .decide(
                    &record,
                    ApprovalDecision::Approve,
                    zen_agent_domain::ApprovalScope::Once,
                    "local".into(),
                    "once".into(),
                    now,
                )
                .await?
            {
                DecideScopedApprovalOutcome::Resolved(r) => r,
                _ => bail!("decision failed"),
            };
            policy.consume(&id, resolved.updated_at, now).await?;
            if index != 2 {
                store
                    .create_tool_call(zen_agent_domain::ToolCallRecord {
                        tool_call_id: zen_agent_domain::ToolCallId(Uuid::parse_str(
                            &record.tool_call_id,
                        )?),
                        task_id: record.task_id.clone(),
                        session_id: record.session_id.clone(),
                        tool_name: record.tool_name,
                        input_json: "{}".into(),
                        lifecycle_state: if index == 0 {
                            ToolCallLifecycleState::Denied
                        } else {
                            ToolCallLifecycleState::Running
                        },
                        output_json: Some(
                            r#"{"reason_code":"policy_tool_execution_ambiguous"}"#.into(),
                        ),
                        created_at: now,
                        updated_at: now,
                    })
                    .await?;
            }
            tasks.push(record.task_id);
        }
        assert_eq!(service.reconcile_policy_tool_claims(1).await?, 3);
        for task in tasks {
            assert_eq!(
                store.get_task(&task).await?.unwrap().lifecycle_state,
                TaskLifecycleState::Failed
            );
        }
        assert_eq!(service.reconcile_policy_tool_claims(1).await?, 0);
        assert!(!dir.path().join("workspace/note.txt").exists());
        Ok(())
    }
}
