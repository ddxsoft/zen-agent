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
    AssistantTurnCompletedPayload, BackgroundJobId, BackgroundJobLifecycleState,
    BackgroundJobRecord, BackgroundJobScheduledPayload, BackgroundJobStartedPayload,
    ContextSignalEmittedPayload, MemoryArchivistMode, MemoryArchivistPreset,
    MemoryArchivistThresholdInput, MemoryDepositionDegradedReason, MemoryDepositionPolicy,
    MemoryDepositionRunSummary, RuntimeEventKind, RuntimeEventRecord, SchedulerFailureClass,
    SchedulerMutationOutcome, SchedulerRetryDisposition, ScopedApprovalRequestRecord,
    TaskCreatedPayload, TaskEventId, TaskEventKind, TaskEventRecord, TaskId, TaskLifecycleState,
    TaskRecord, TaskStateChangedPayload, TaskTransitionedPayload, ToolCallCompletedPayload,
    ToolCallLifecycleState, ToolCallRequestedPayload, ToolRuntimeContractKind, ToolRuntimeOutcome,
};
use zen_agent_ports::{
    ApprovalDecision, BackgroundJobClaimRequest, BackgroundJobCompletionRequest,
    BackgroundJobFailureRequest, BackgroundJobLeaseRenewRequest, BackgroundJobPublication,
    BackgroundJobRecoveryRequest, BackgroundJobStorePort, ClaimedBackgroundJob,
    ConsumePolicyToolOutcome, DecideScopedApprovalOutcome, LearningIntentStorePort,
    LegacyApprovalHistoryReader, MemoryDepositionStorePort, MemoryStorePort, SessionStorePort,
    TaskEventStorePort, TaskStorePort, ToolCallStorePort,
};

use zen_agent_runtime_query::{TaskQueries, TaskQueryPorts};

use crate::{
    app::{
        contracts::{
            ApprovalCommands, ChannelTaskReader, LearningTaskReader, RuntimeEventJournal,
            SessionTaskDiagnosticsInput, TaskCommands, TaskDiagnosticsReader,
        },
        core_types::{
            ApprovalPolicyToolAction, ApprovalResponseResolution, ApprovalResponseResolutionInput,
            ApprovedToolContinuationPreparation, PolicyToolApprovalOutcome,
            PolicyToolApprovalRequest, RuntimeTaskTransitionOutcome, TaskExecutionState,
            TaskTransitionInput,
        },
        policy_tool_approval_handoff::PolicyToolApprovalHandoff,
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
            ApprovalRequestSnapshot, BackgroundJobSnapshot, RememberedApprovalDecisionSnapshot,
            TaskEventDeltaSnapshot, TaskRuntimeSnapshot,
        },
        workflow::approvals::{build_approval_request_snapshot, parse_policy_tool_approval_action},
        workflow::background_jobs::{
            build_background_job_snapshot, execute_deterministic_background_job,
            persist_background_job_administrative_change,
        },
        workflow::tool_calls::{tool_event_output_projection, tool_runtime_contract_output_json},
    },
};

mod approvals;
mod background_jobs;

#[derive(Clone)]
pub(crate) struct TaskServiceDeps {
    pub memory_evidence: Arc<dyn zen_agent_ports::MemoryEvidenceStorePort>,
    pub runtime_events: Arc<dyn zen_agent_ports::RuntimeEventStorePort>,
    pub tasks: Arc<dyn TaskStorePort>,
    pub task_events: Arc<dyn TaskEventStorePort>,
    pub approvals: Arc<dyn LegacyApprovalHistoryReader>,
    pub remembered_approval_revoker:
        Option<Arc<dyn zen_agent_ports::RememberedApprovalRevokerPort>>,
    pub scoped_approvals: Option<Arc<ScopedApprovalHandoff>>,
    pub policy_tool_approvals: Option<Arc<PolicyToolApprovalHandoff>>,
    pub sandbox_process_bridge: Option<Arc<SandboxProcessBridge>>,
    pub sessions: Arc<dyn SessionStorePort>,
    pub tool_calls: Arc<dyn ToolCallStorePort>,
    pub background_jobs: Arc<dyn BackgroundJobStorePort>,
    pub journal: Arc<dyn RuntimeEventJournal>,
    #[allow(dead_code)]
    pub memories: Arc<dyn MemoryStorePort>,
    pub memory_deposition: Arc<dyn MemoryDepositionStorePort>,
    pub learning_intents: Arc<dyn LearningIntentStorePort + Send + Sync>,
    pub memory_deposition_policy: MemoryDepositionPolicy,
    #[allow(dead_code)]
    pub workspace_root: std::path::PathBuf,
    pub local_approval_profile_id: String,
}

#[derive(Debug, Clone)]
pub(crate) struct TurnCancellationTaskOutcome {
    pub task: TaskRecord,
    pub last_tool_call_id: Option<String>,
    pub next_sequence_no: i64,
}

#[derive(Clone)]
pub(crate) struct TaskService {
    deps: TaskServiceDeps,
    queries: TaskQueries,
    archivist_running: Arc<Mutex<HashSet<String>>>,
}

impl TaskService {
    pub(crate) fn new(deps: TaskServiceDeps) -> Self {
        let queries = TaskQueries::new(TaskQueryPorts {
            tasks: deps.tasks.clone(),
            task_events: deps.task_events.clone(),
            approvals: deps.approvals.clone(),
            scoped_approvals: deps
                .scoped_approvals
                .as_deref()
                .map(ScopedApprovalHandoff::authority_handle),
            policy_tool_approvals: deps
                .policy_tool_approvals
                .as_deref()
                .map(PolicyToolApprovalHandoff::authority),
            background_jobs: deps.background_jobs.clone(),
        });
        Self {
            deps,
            queries,
            archivist_running: Arc::new(Mutex::new(HashSet::new())),
        }
    }

    pub(crate) fn queries(&self) -> &TaskQueries {
        &self.queries
    }

    pub(crate) const fn service_name(&self) -> &'static str {
        "task"
    }

    pub(crate) async fn get_task_record(&self, task_id: &TaskId) -> Result<Option<TaskRecord>> {
        self.deps.tasks.get_task(task_id).await
    }

    pub(crate) async fn is_internal_subagent_task(&self, task_id: &TaskId) -> Result<bool> {
        match self.deps.tasks.get_task(task_id).await? {
            Some(task) => self.deps.sessions.is_internal_subagent_session(&task.session_id).await,
            None => Ok(false),
        }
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
        anyhow::ensure!(
            !self.deps.sessions.is_internal_subagent_session(&task.session_id).await?,
            "team.resource.not_found"
        );
        let session_id = task.session_id.clone();
        let mut next_sequence_no = self.deps.journal.list(&session_id).await?.len() as i64 + 1;

        match task.lifecycle_state {
            TaskLifecycleState::Queued | TaskLifecycleState::Planned => {}
            TaskLifecycleState::WaitingApproval => {}
            TaskLifecycleState::WaitingInteraction => {
                return Err(anyhow!("interaction.cancel_turn_required"));
            }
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
                scoped.discard_turn(&task.session_id, &task.turn_id).await?;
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
        self.queries.build_runtime_snapshot(canceled).await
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
                scoped.discard_turn(session_id, turn_id).await?;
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
            Some(task_id) => self.queries.get_task(task_id.to_owned()).await?,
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
        subagent_preset: Option<zen_agent_domain::SubagentPreset>,
    ) -> Result<TaskExecutionState> {
        let now = OffsetDateTime::now_utc();
        let created = self
            .deps
            .tasks
            .create_prompt_task_with_preset(TaskRecord {
                task_id: reserved_task_id.unwrap_or_else(|| TaskId(Uuid::new_v4())),
                session_id: session.session_id.clone(),
                turn_id: turn_id.clone(),
                workspace_id: session.workspace_id.clone(),
                input_text: prompt_text.clone(),
                lifecycle_state: TaskLifecycleState::Queued,
                created_at: now,
                updated_at: now,
            }, subagent_preset)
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
impl LearningTaskReader for TaskService {
    async fn get_learning_task(&self, task_id: &TaskId) -> Result<Option<TaskRecord>> {
        self.deps.tasks.get_task(task_id).await
    }

    async fn get_learning_session_owner(
        &self,
        session_id: &zen_agent_domain::SessionId,
    ) -> Result<Option<zen_agent_domain::UserId>> {
        Ok(self
            .deps
            .sessions
            .get_session(session_id)
            .await?
            .map(|session| session.owner_id))
    }
}

#[async_trait]
impl ChannelTaskReader for TaskService {
    async fn get_channel_task(
        &self,
        task_id: &zen_agent_domain::TaskId,
    ) -> Result<Option<TaskRecord>> {
        self.deps.tasks.get_task(task_id).await
    }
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

#[cfg(test)]
fn same_output_workspace_root(
    session_root: &std::path::Path,
    binding_root: &std::path::Path,
) -> bool {
    normalized_output_workspace_root(session_root) == normalized_output_workspace_root(binding_root)
}

#[cfg(test)]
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
            || (payload.requested_action != "native.shell.run"
                && !payload.requested_action.starts_with("native.shell.run:"))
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
                    expected_updated_at: None,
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
                staging_spec: None,
                turn_id: task.turn_id.clone(),
                tool_call_id: Uuid::new_v4().to_string(),
                input_json: "{}".into(),
                completion_mode: "document_export".into(),
                sandbox_profile_name: "document".into(),
                estimated_tool_units: 0,
                execution_summary_override: None,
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
                        expected_updated_at: None,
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
        tests::{
            output_broker::{OutputCall, ScriptedOutputBroker},
            support::ScriptedSandboxRuntime,
        },
        EffectAdmissionGate,
    };
    use zen_agent_adapters::{
        migrate_approval_authority_v0200, SqliteApprovalAuthorityStore, SqliteRuntimeStateStore,
    };
    use zen_agent_domain::{
        ApprovalPresentationV1, ApprovalRequestLifecycle, ApprovalScope, ApprovalTtlPolicy,
        BackendKind, ExecutionOrigin, RiskClass, ScopedApprovalRequestId,
        ScopedApprovalRequestRecord, SecurityDigest, SessionId, SessionLifecycleState,
        SessionRecord, ToolCallId, ToolCallRecord,
    };
    use zen_agent_ports::{ApprovalAuthorityStorePort, PendingBrokeredOutputBinding};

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
            trust_binding: None,
            request_id: request_id.clone(),
            requested_execution_id: candidate.source_execution_id().clone(),
            task_id: task.task_id.clone(),
            session_id: session_id.clone(),
            turn_id: task.turn_id.clone(),
            tool_call_id: Uuid::new_v4().to_string(),
            origin: ExecutionOrigin::LocalInteractive,
            operator_routing_identity: "local-user".to_owned(),
            approver_route: zen_agent_domain::ApproverRoute::SelfApproval,
            target_project_id: None,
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
                risk_class: None,
                approval_mode: None,
                policy_revision: None,
            },
            sequence_start: 1,
            completion_mode: "model_turn_loop".into(),
            approval_source: zen_agent_domain::ApprovalSource::ExistingClient,
            web_approval_binding: None,
            mcp_approval_binding_digest: None,
            mcp_grant_binding_digest: None,
            mcp_mutation_scope: None,
            mcp_network_scope: None,
            mcp_risk_class: None,
            mcp_grant_expires_at: None,
            mcp_grant_allows_session: false,
            sealed_binding: None,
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
        assert!(first
            .reason_codes
            .contains(zen_agent_domain::POLICY_TOOL_WORKSPACE_SESSION_REASON_CODE));
        // Workspace grants use their own fixed policy revision. Exercise the
        // ordinary policy revision fence with an explicit Once-only request.
        let mut once_only = input.clone();
        once_only.ingress = once_only.ingress.with_local_workbench_provenance();
        once_only.provider_tool_call_id = Some("call-once".into());
        let once = policy.admit(once_only).await?.record;
        assert!(once
            .reason_codes
            .contains(zen_agent_domain::POLICY_TOOL_ONCE_REASON_CODE));
        let changed = policy
            .as_ref()
            .clone()
            .with_policy_revision(&format!("sha256:{}", "f".repeat(64)));
        let error = changed
            .decide_for_actor(
                None,
                &once,
                ApprovalDecision::Approve,
                zen_agent_domain::ApprovalScope::Once,
                "operator".into(),
                String::new(),
                OffsetDateTime::now_utc(),
            )
            .await
            .unwrap_err();
        assert!(error.to_string().contains("policy_changed"));
        let error = changed
            .consume(&once.request_id, once.updated_at, OffsetDateTime::now_utc())
            .await
            .err()
            .expect("old policy cannot consume");
        assert!(error.to_string().contains("policy_changed"));
        let retried = policy.admit(input.clone()).await?.record;
        assert_eq!(first.request_id, retried.request_id);
        input.provider_tool_call_id = Some("call-2".into());
        let second = policy.admit(input).await?.record;
        assert_ne!(first.tool_call_id, second.tool_call_id);
        assert_ne!(first.request_id, second.request_id);
        Ok(())
    }

    fn restart_builder(dir: &tempfile::TempDir) -> crate::RuntimeBuilder {
        crate::RuntimeBuilder::sqlite_defaults()
            .with_database_url(format!(
                "sqlite://{}",
                dir.path().join("runtime.db").display()
            ))
            .with_workspace_root(dir.path().join("workspace"))
    }

    async fn pending_write(
        dir: &tempfile::TempDir,
    ) -> Result<(crate::ZenAgentApp, ScopedApprovalRequestRecord)> {
        let app = restart_builder(dir).build().await?;
        let session = app.session().start_session().await?;
        let pending = app
            .session()
            .submit_prompt(
                session.session_id,
                r#"tool:native.fs.write {"path":"note.txt","content":"approved"}"#.into(),
            )
            .await?;
        let id = ScopedApprovalRequestId::parse(&pending.approval_request_id.unwrap())?;
        let policy = app
            .architecture()
            .task_service()
            .deps
            .policy_tool_approvals
            .as_ref()
            .unwrap();
        let request = policy.get_request(&id).await?.unwrap();
        assert_eq!(request.turn_id, pending.turn_id);
        assert_eq!(request.task_id.0.to_string(), pending.task_id);
        Ok((app, request))
    }

    #[tokio::test]
    async fn m0_review_pending_policy_can_resume_after_restart() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (app, request) = pending_write(&dir).await?;
        let id = request.request_id.to_string();
        drop(app);
        let restarted = restart_builder(&dir).build().await?;
        let service = restarted.architecture().task_service();
        assert!(request
            .reason_codes
            .contains(zen_agent_domain::POLICY_TOOL_WORKSPACE_SESSION_REASON_CODE));
        let (_, _, recoverable) = service.approval_turn_binding(&id).await?;
        assert_eq!(recoverable.as_ref(), Some(&request.task_id));
        let result = restarted
            .task()
            .respond_approval(id.clone(), "approve".into(), "once".into())
            .await?;
        assert_eq!(result.task_lifecycle_state, "COMPLETED");
        assert_eq!(result.turn_id, request.turn_id);
        assert!(restarted
            .architecture()
            .turn_cancellations
            .context(&result.session_id, &result.turn_id)?
            .is_none());
        assert!(restarted
            .task()
            .respond_approval(id, "approve".into(), "retry".into())
            .await
            .is_err());
        assert_eq!(
            service
                .deps
                .tool_calls
                .list_task_tool_calls(&request.task_id)
                .await?
                .len(),
            1
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("workspace/note.txt"))?,
            "approved"
        );
        Ok(())
    }

    #[derive(Clone)]
    struct DelayedApprovalRunner {
        runtime: crate::app::composition::RuntimeArchitecture,
        started: Arc<tokio::sync::Notify>,
        resume: Arc<tokio::sync::Notify>,
        finished: Arc<tokio::sync::Notify>,
    }

    #[async_trait::async_trait]
    impl crate::task::service::ApprovedToolContinuationRunner for DelayedApprovalRunner {
        async fn continue_approved_tool_response(
            &self,
            resolution: ApprovalResponseResolution,
        ) -> Result<crate::ApprovalResponseResult> {
            self.started.notify_one();
            self.resume.notified().await;
            let session = resolution.task.session_id.0.to_string();
            assert_eq!(
                zen_agent_ports::current_model_route_scope()
                    .unwrap()
                    .session_id,
                Some(session.clone())
            );
            assert_eq!(
                zen_agent_ports::current_mcp_session_scope()
                    .unwrap()
                    .session_id,
                session
            );
            let result = self
                .runtime
                .continue_approved_tool_response(resolution)
                .await;
            self.finished.notify_one();
            result
        }
    }

    #[tokio::test]
    async fn restart_policy_dropped_waiter_preserves_work_and_explicit_turn_cancel() -> Result<()> {
        for cancel in [false, true] {
            let dir = tempfile::tempdir()?;
            let (app, request) = pending_write(&dir).await?;
            drop(app);
            let restarted = restart_builder(&dir).build().await?;
            let runtime = restarted.architecture();
            let runner = DelayedApprovalRunner {
                runtime: runtime.clone(),
                started: Arc::default(),
                resume: Arc::default(),
                finished: Arc::default(),
            };
            let service = crate::task::service::TaskAppService::new(
                runtime,
                runtime.task_service(),
                runtime.tool_service(),
                runtime.task_graph_store(),
                &runner,
                runtime,
            );
            let session_id = request.session_id.0.to_string();
            let id = request.request_id.to_string();
            let response = service.respond_approval(id.clone(), "approve".into(), "confirm".into());
            let mut waiter = Box::pin(zen_agent_ports::with_model_route_scope(
                zen_agent_ports::ModelRouteScope {
                    session_id: Some(session_id.clone()),
                    ..Default::default()
                },
                zen_agent_ports::with_mcp_session_scope(
                    zen_agent_ports::McpSessionScope::new("local", session_id.clone()),
                    response,
                ),
            ));
            tokio::select! {
                _ = runner.started.notified() => (),
                _ = &mut waiter => bail!("approval returned before entering continuation"),
            }
            drop(waiter);
            assert!(service
                .respond_approval(id, "approve".into(), "retry".into())
                .await
                .is_err());
            if cancel {
                let outcome = restarted
                    .session()
                    .cancel_turn(crate::CancelTurnInput {
                        session_id,
                        turn_id: request.turn_id.clone(),
                        reason: "cancel".into(),
                        request_id: "cancel-after-disconnect".into(),
                    })
                    .await?;
                assert_eq!(outcome.outcome, crate::CancelTurnOutcome::Accepted);
            }
            runner.resume.notify_one();
            tokio::time::timeout(
                std::time::Duration::from_secs(5),
                runner.finished.notified(),
            )
            .await?;
            assert!(runtime.turn_cancellations.active_session_ids().is_empty());
            let deps = &runtime.task_service().deps;
            let task = deps.tasks.get_task(&request.task_id).await?.unwrap();
            assert_eq!(
                task.lifecycle_state,
                if cancel {
                    TaskLifecycleState::Canceled
                } else {
                    TaskLifecycleState::Completed
                }
            );
            assert_eq!(
                deps.tool_calls
                    .list_task_tool_calls(&request.task_id)
                    .await?
                    .len(),
                usize::from(!cancel)
            );
            assert_eq!(dir.path().join("workspace/note.txt").exists(), !cancel);
        }
        Ok(())
    }

    #[derive(Clone, Default)]
    struct TwoApprovalModel(Arc<std::sync::atomic::AtomicUsize>);

    #[async_trait::async_trait]
    impl zen_agent_ports::ChatModelPort for TwoApprovalModel {
        fn model_label(&self) -> String {
            "two-approvals".into()
        }

        async fn complete(
            &self,
            request: zen_agent_domain::ChatCompletionRequest,
        ) -> Result<zen_agent_domain::ChatCompletionResult> {
            let round = self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if round >= 2 {
                return zen_agent_adapters::StubChatModel.complete(request).await;
            }
            Ok(zen_agent_domain::ChatCompletionResult {
                outcome: zen_agent_domain::ChatCompletionOutcome::ToolCalls {
                    tool_calls: vec![zen_agent_domain::ModelToolCall {
                        tool_call_id: format!("approval-round-{round}"),
                        tool_name: "legacy.echo".into(),
                        arguments_json: r#"{"text":"hello"}"#.into(),
                    }],
                },
            })
        }
    }

    #[tokio::test]
    async fn restart_policy_keeps_a_later_approval_only_after_previous_execution_settles(
    ) -> Result<()> {
        for unfinished in [false, true] {
            let dir = tempfile::tempdir()?;
            let model = TwoApprovalModel::default();
            let build = || {
                restart_builder(&dir)
                    .with_max_model_tool_turns(4)
                    .build_with_chat_model(model.clone())
            };
            let app = build().await?;
            let session = app.session().start_session().await?;
            let pending = app
                .session()
                .submit_prompt(
                    session.session_id.clone(),
                    "please request approval to echo hello".into(),
                )
                .await?;
            let first = pending.approval_request_id.unwrap();
            let response = app
                .task()
                .respond_approval(first.clone(), "approve".into(), "first".into())
                .await?;
            assert_eq!(response.task_lifecycle_state, "WAITING_APPROVAL");
            let active = app
                .task()
                .list_session_approvals(session.session_id, true)
                .await?;
            assert_eq!(active.len(), 1);
            let second = active[0].approval_request_id.clone();
            assert_ne!(first, second);
            let task = TaskId(Uuid::parse_str(&pending.task_id)?);
            let calls = &app.architecture().task_service().deps.tool_calls;
            let mut executed = calls.list_task_tool_calls(&task).await?;
            assert_eq!(executed.len(), 1);
            let mut call = executed.pop().unwrap();
            assert_eq!(call.lifecycle_state, ToolCallLifecycleState::Succeeded);
            if unfinished {
                call.lifecycle_state = ToolCallLifecycleState::Running;
                call.output_json = None;
                calls.update_tool_call(call).await?;
            }
            drop(app);
            let restarted = build().await?;
            let deps = &restarted.architecture().task_service().deps;
            let state = deps.tasks.get_task(&task).await?.unwrap().lifecycle_state;
            if unfinished {
                assert_eq!(state, TaskLifecycleState::Failed);
                assert!(restarted
                    .task()
                    .respond_approval(second, "approve".into(), "second".into())
                    .await
                    .is_err());
                assert_eq!(deps.tool_calls.list_task_tool_calls(&task).await?.len(), 1);
            } else {
                assert_eq!(state, TaskLifecycleState::WaitingApproval);
                let completed = restarted
                    .task()
                    .respond_approval(second, "approve".into(), "second".into())
                    .await?;
                assert_eq!(completed.task_lifecycle_state, "COMPLETED");
                assert_eq!(deps.tool_calls.list_task_tool_calls(&task).await?.len(), 2);
            }
        }
        Ok(())
    }

    #[tokio::test]
    async fn restart_policy_denial_finishes_once_and_releases_turn() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (app, request) = pending_write(&dir).await?;
        drop(app);
        let restarted = restart_builder(&dir).build().await?;
        let id = request.request_id.to_string();
        let denied = restarted
            .task()
            .respond_approval(id.clone(), "deny".into(), "decline".into())
            .await?;
        assert_eq!(denied.task_lifecycle_state, "CANCELED");
        assert!(restarted
            .architecture()
            .turn_cancellations
            .active_session_ids()
            .is_empty());
        assert!(restarted
            .task()
            .respond_approval(id, "approve".into(), "retry".into())
            .await
            .is_err());
        assert!(!dir.path().join("workspace/note.txt").exists());
        Ok(())
    }

    async fn decide_once(
        service: &TaskService,
        request: &ScopedApprovalRequestRecord,
    ) -> Result<()> {
        let policy = service.deps.policy_tool_approvals.as_ref().unwrap();
        let decision = policy
            .decide(
                request,
                ApprovalDecision::Approve,
                ApprovalScope::Once,
                "local".into(),
                "confirm".into(),
                OffsetDateTime::now_utc(),
            )
            .await?;
        assert!(matches!(decision, DecideScopedApprovalOutcome::Resolved(_)));
        Ok(())
    }

    async fn assert_restart_blocked(
        dir: &tempfile::TempDir,
        request: &ScopedApprovalRequestRecord,
        state: ApprovalRequestLifecycle,
    ) -> Result<()> {
        let app = restart_builder(dir).build().await?;
        let service = app.architecture().task_service();
        let policy = service.deps.policy_tool_approvals.as_ref().unwrap();
        let id = request.request_id.to_string();
        let options = crate::RespondApprovalOptions {
            requested_scope: Some(ApprovalScope::Once),
            ..Default::default()
        };
        assert!(app
            .task()
            .respond_approval_with_options(id, "approve".into(), "confirm".into(), options)
            .await
            .is_err());
        let persisted = policy.get_request(&request.request_id).await?.unwrap();
        assert_eq!(persisted.state, state);
        assert!(app
            .architecture()
            .turn_cancellations
            .active_session_ids()
            .is_empty());
        assert!(!dir.path().join("workspace/note.txt").exists());
        Ok(())
    }

    #[tokio::test]
    async fn restart_policy_preserves_already_approved_once_scope() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (app, request) = pending_write(&dir).await?;
        decide_once(app.architecture().task_service(), &request).await?;
        drop(app);
        let restarted = restart_builder(&dir).build().await?;
        let result = restarted
            .task()
            .respond_approval(
                request.request_id.to_string(),
                "approve".into(),
                "retry".into(),
            )
            .await?;
        assert_eq!(result.effective_scope, ApprovalScope::Once);
        assert_eq!(result.task_lifecycle_state, "COMPLETED");
        assert_eq!(
            restarted
                .architecture()
                .task_service()
                .deps
                .journal
                .list(&request.session_id)
                .await?
                .iter()
                .filter(|event| event.event_kind == RuntimeEventKind::ApprovalResolved)
                .count(),
            1
        );
        Ok(())
    }

    async fn append_resolution(
        service: &TaskService,
        request: &ScopedApprovalRequestRecord,
    ) -> Result<()> {
        let task = service
            .deps
            .tasks
            .get_task(&request.task_id)
            .await?
            .unwrap();
        let mut sequence = service.deps.journal.list(&request.session_id).await?.len() as i64 + 1;
        service
            .append_scoped_approval_resolved_event(request, &task, &mut sequence, "recorded".into())
            .await
    }

    #[tokio::test]
    async fn restart_policy_rejects_denied_journal_with_stale_pending_authority() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (app, request) = pending_write(&dir).await?;
        let mut denied = request.clone();
        denied.state = ApprovalRequestLifecycle::Denied;
        append_resolution(app.architecture().task_service(), &denied).await?;
        drop(app);
        assert_restart_blocked(&dir, &request, ApprovalRequestLifecycle::Pending).await
    }

    #[tokio::test]
    async fn restart_policy_requires_at_most_one_matching_approved_resolution() -> Result<()> {
        for count in [1, 2] {
            let dir = tempfile::tempdir()?;
            let (app, request) = pending_write(&dir).await?;
            let service = app.architecture().task_service();
            decide_once(service, &request).await?;
            let approved = service
                .deps
                .policy_tool_approvals
                .as_ref()
                .unwrap()
                .get_request(&request.request_id)
                .await?
                .unwrap();
            for _ in 0..count {
                append_resolution(service, &approved).await?;
            }
            drop(app);
            if count == 2 {
                assert_restart_blocked(&dir, &request, ApprovalRequestLifecycle::Approved).await?;
                continue;
            }
            let restarted = restart_builder(&dir).build().await?;
            let result = restarted
                .task()
                .respond_approval(
                    request.request_id.to_string(),
                    "approve".into(),
                    "retry".into(),
                )
                .await?;
            assert_eq!(result.task_lifecycle_state, "COMPLETED");
            let events = restarted
                .architecture()
                .task_service()
                .deps
                .journal
                .list(&request.session_id)
                .await?;
            assert_eq!(
                events
                    .iter()
                    .filter(|event| event.event_kind == RuntimeEventKind::ApprovalResolved)
                    .count(),
                1
            );
        }
        Ok(())
    }

    #[tokio::test]
    async fn restart_policy_rejects_approved_request_for_cancelled_task_before_consume(
    ) -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (app, request) = pending_write(&dir).await?;
        let service = app.architecture().task_service();
        decide_once(service, &request).await?;
        // Model a crash after the terminal task write, before authority cleanup.
        let mut task = service
            .deps
            .tasks
            .get_task(&request.task_id)
            .await?
            .unwrap();
        task.lifecycle_state = TaskLifecycleState::Canceled;
        service.deps.tasks.update_task(task).await?;
        drop(app);

        assert_restart_blocked(&dir, &request, ApprovalRequestLifecycle::Approved).await
    }

    #[tokio::test]
    async fn restart_policy_rejects_rebound_continuation_owner() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (app, request) = pending_write(&dir).await?;
        let service = app.architecture().task_service();
        let policy = service.deps.policy_tool_approvals.as_ref().unwrap();
        let mut binding = policy.get_binding(&request.request_id).await?.unwrap();
        binding.continuation.as_mut().unwrap().owner_id = zen_agent_domain::UserId(Uuid::new_v4());
        let authority = SqliteApprovalAuthorityStore::connect_v0200_fenced(
            &dir.path().join("runtime.db"),
            policy.ttl_policy().clone(),
        )
        .await?;
        authority
            .overwrite_policy_tool_binding_for_test(
                &request.request_id,
                &serde_json::to_string(&binding)?,
            )
            .await?;
        drop(authority);
        drop(app);
        assert_restart_blocked(&dir, &request, ApprovalRequestLifecycle::Pending).await
    }

    #[tokio::test]
    async fn restart_policy_rejects_existing_execution_before_decision() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (app, request) = pending_write(&dir).await?;
        let service = app.architecture().task_service();
        let now = OffsetDateTime::now_utc();
        service
            .deps
            .tool_calls
            .create_tool_call(ToolCallRecord {
                tool_call_id: ToolCallId(Uuid::parse_str(&request.tool_call_id)?),
                task_id: request.task_id.clone(),
                session_id: request.session_id.clone(),
                tool_name: request.tool_name.clone(),
                input_json: "{}".into(),
                lifecycle_state: ToolCallLifecycleState::Succeeded,
                output_json: Some("{}".into()),
                created_at: now,
                updated_at: now,
            })
            .await?;
        drop(app);
        assert_restart_blocked(&dir, &request, ApprovalRequestLifecycle::Pending).await
    }

    #[tokio::test]
    async fn restart_policy_cannot_reopen_a_recent_terminal_turn() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (app, request) = pending_write(&dir).await?;
        let turns = &app.architecture().turn_cancellations;
        let turn = turns
            .context(&request.session_id.0.to_string(), &request.turn_id)?
            .unwrap();
        assert!(turn.try_claim_terminal(crate::session::cancellation::TurnTerminalOutcome::Failed));
        turn.persist_terminal(9)?;
        assert!(app
            .task()
            .respond_approval(
                request.request_id.to_string(),
                "approve".into(),
                "confirm".into()
            )
            .await
            .is_err());
        assert!(turns.active_session_ids().is_empty());
        assert!(!dir.path().join("workspace/note.txt").exists());
        Ok(())
    }

    #[tokio::test]
    async fn restart_policy_rejects_terminal_journal_even_if_task_still_waiting() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (app, request) = pending_write(&dir).await?;
        let journal = &app.architecture().task_service().deps.journal;
        let mut sequence = journal.list(&request.session_id).await?.len() as i64 + 1;
        journal
            .append(
                &request.session_id,
                &mut sequence,
                RuntimeEventKind::AssistantTurnCompleted,
                serde_json::to_string(&AssistantTurnCompletedPayload {
                    task_id: request.task_id.0.to_string(),
                    turn_id: request.turn_id.clone(),
                    assistant_text: "done".into(),
                })?,
            )
            .await?;
        drop(app);
        assert_restart_blocked(&dir, &request, ApprovalRequestLifecycle::Pending).await
    }

    #[tokio::test]
    async fn restart_policy_failed_response_does_not_strand_or_steal_a_turn() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (app, request) = pending_write(&dir).await?;
        let id = request.request_id.to_string();
        drop(app);
        let restarted = restart_builder(&dir).build().await?;
        let task = restarted.task();
        let turns = &restarted.architecture().turn_cancellations;
        assert!(task
            .respond_approval_with_options(
                id.clone(),
                "approve".into(),
                "confirm".into(),
                crate::RespondApprovalOptions {
                    session_id: Some(Uuid::new_v4().to_string()),
                    ..Default::default()
                },
            )
            .await
            .is_err());
        assert!(turns.active_session_ids().is_empty());
        let (first, second) = tokio::join!(
            task.respond_approval(id.clone(), "approve".into(), "confirm".into()),
            task.respond_approval(id, "approve".into(), "confirm".into()),
        );
        assert_ne!(
            first.is_ok(),
            second.is_ok(),
            "exactly one response must win"
        );
        assert_eq!(first.or(second)?.task_lifecycle_state, "COMPLETED");
        let service = restarted.architecture().task_service();
        assert_eq!(
            service
                .deps
                .tool_calls
                .list_task_tool_calls(&request.task_id)
                .await?
                .len(),
            1
        );
        assert!(turns.active_session_ids().is_empty());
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

#[cfg(test)]
mod t3_task_convergence_tests {
    use anyhow::Result;
    use uuid::Uuid;

    #[tokio::test]
    async fn task_service_rejects_invalid_and_missing_targets_without_side_effects() -> Result<()> {
        let app = crate::RuntimeTestBuilder::sqlite().build_app().await?;

        assert!(app.task().get_task("not-a-uuid".to_owned()).await.is_err());
        assert!(app
            .task()
            .cancel_task(Uuid::new_v4().to_string(), "missing".to_owned())
            .await
            .is_err());
        assert!(app.task().list_tasks().await?.is_empty());
        assert!(app
            .task()
            .get_approval_request(Uuid::new_v4().to_string())
            .await?
            .is_none());
        let registered = app
            .list_registered_tools(zen_agent_ports::ToolSpecQuery::all())
            .await?;
        let visible = app.list_visible_tools_for_model().await?;
        assert!(!registered.is_empty());
        assert!(visible.len() <= registered.len());
        let _ = app.list_tool_registry_conflicts().await?;
        Ok(())
    }

    #[test]
    fn task_domain_eliminates_runtime_architecture_pass_throughs_and_splits_submodules() {
        let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let composition = std::fs::read_to_string(
            manifest_dir.join("src/app/composition/extensions_memory_task_tool.rs"),
        )
        .expect("read extensions_memory_task_tool.rs");
        for removed in [
            "async fn list_session_tasks(",
            "async fn list_task_events(",
            "async fn list_task_event_records(",
            "async fn list_task_events_after(",
            "async fn create_prompt_task(",
            "async fn get_approval_request(",
            "async fn list_remembered_approvals(",
            "async fn revoke_remembered_approval(",
            "async fn get_background_job(",
            "async fn list_task_background_jobs(",
            "async fn run_due_background_jobs_once(",
            "async fn enqueue_memory_archivist_for_test(",
            "async fn cancel_task_for_owner(",
            "async fn cancel_task(",
            "async fn complete_resolved_approval_without_tool_continuation(",
            "async fn expire_pending_approvals(",
            "async fn reconcile_fail_closed_approvals(",
            "async fn prepare_approved_tool_continuation(",
            "async fn register_background_prompt(",
        ] {
            assert!(
                !composition.contains(removed),
                "task pure pass-through must be removed from composition layer: {removed}"
            );
        }

        let session_delegates = std::fs::read_to_string(
            manifest_dir.join("src/app/runtime_architecture_session_delegates.rs"),
        )
        .expect("read runtime_architecture_session_delegates.rs");
        for removed in [
            "async fn get_task(",
            "async fn get_task_record(",
            "async fn list_tasks(",
        ] {
            assert!(
                !session_delegates.contains(removed),
                "task query pass-through must be removed from runtime_architecture_session_delegates.rs: {removed}"
            );
        }

        let task_root = std::fs::read_to_string(manifest_dir.join("src/app/services/task.rs"))
            .expect("read services/task.rs");
        let task_prod = task_root.split("#[cfg(test)]").next().unwrap_or(&task_root);
        for submodule in ["mod approvals;", "mod background_jobs;"] {
            assert!(
                task_prod.contains(submodule),
                "services/task.rs must declare split submodule {submodule}"
            );
        }
        assert!(manifest_dir
            .join("src/app/services/task/approvals.rs")
            .is_file());
        assert!(manifest_dir
            .join("src/app/services/task/background_jobs.rs")
            .is_file());
    }
}
