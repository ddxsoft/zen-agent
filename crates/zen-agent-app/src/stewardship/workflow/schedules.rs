use anyhow::{anyhow, Result};
use async_trait::async_trait;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_domain::{
    normalize_schedule_timezone, AutonomyLevel, FollowUpTask, ScheduleIntent, ScheduleIntentId,
    ScheduleIntentRecurrence, ScheduleMissedRunPolicy, ScheduleRetryPolicy, ScheduleRunPreview,
    ScheduleRunReasonCode, ScheduledAutomationRun, ScheduledAutomationRunId,
    ScheduledAutomationRunKind, ScheduledAutomationRunState, SchedulerClaim, SchedulerFailureClass,
    SchedulerGatePolicy, SchedulerMutationOutcome, SchedulerRetryDisposition, StewardshipGoal,
    WatchTrigger, WatchTriggerState,
};
use zen_agent_ports::{
    ScheduledAutomationClaimRequest, ScheduledAutomationCompletionRequest,
    ScheduledAutomationFailureRequest, ScheduledAutomationLeaseRenewRequest,
    ScheduledAutomationRecoveryRequest, StewardshipStorePort,
};

use crate::scheduler::{
    background_job::{retry_due_at_for_uuid, sanitize_scheduler_error},
    config::{SchedulerRetryConfig, SchedulerWorkerConfig},
    recurrence::RecurrenceCalculator,
    worker::{run_with_lease_heartbeat, LeaseBoundWorkOutcome},
};
use crate::stewardship::{
    api::{
        DraftFollowUpResumeRequest, ExecuteScheduledAutomationRunsRequest,
        ListUpcomingSchedulesRequest, PreviewScheduleRequest, RejectScheduleIntentRequest,
    },
    snapshot::{
        build_schedule_intent_snapshot, build_schedule_run_preview_snapshot,
        DraftFollowUpResumeSnapshot, ScheduleIntentSnapshot, ScheduleRunPreviewSnapshot,
    },
};

#[derive(Debug)]
pub(crate) struct ScheduledAutomationExecution {
    pub inspected_count: usize,
    pub deduped_count: usize,
    pub missed_count: usize,
    pub claimed_count: usize,
    pub retry_scheduled_count: usize,
    pub dead_lettered_count: usize,
    pub recovery_required_count: usize,
    pub reconciled_count: usize,
    pub stale_fence_count: usize,
    pub runs: Vec<ScheduledAutomationRun>,
}

#[derive(Debug, Clone)]
pub(crate) struct ConfiguredScheduledAutomationRequest {
    pub workspace_id: Option<String>,
    pub holder_id: String,
    pub now: OffsetDateTime,
    pub worker: SchedulerWorkerConfig,
    pub retry: SchedulerRetryConfig,
}

#[async_trait]
pub(crate) trait DraftFollowUpResumeHandoff: Send + Sync {
    async fn execute_draft_resume(
        &self,
        follow_up: FollowUpTask,
        goal: StewardshipGoal,
        request: DraftFollowUpResumeRequest,
    ) -> Result<DraftFollowUpResumeSnapshot>;
}

#[derive(Debug, Clone)]
pub(crate) struct ScheduledActionContext {
    pub run_id: ScheduledAutomationRunId,
    pub action_identity: String,
    pub claim: SchedulerClaim,
}

#[async_trait]
pub(crate) trait ScheduledAutomationHandoff:
    DraftFollowUpResumeHandoff + Send + Sync
{
    async fn execute_scheduled_draft_resume(
        &self,
        context: &ScheduledActionContext,
        follow_up: FollowUpTask,
        goal: StewardshipGoal,
        request: DraftFollowUpResumeRequest,
    ) -> Result<DraftFollowUpResumeSnapshot>;

    async fn create_scheduled_automation_approval_request(
        &self,
        goal: &StewardshipGoal,
        follow_up: &FollowUpTask,
        trigger: &WatchTrigger,
        schedule_intent: Option<&ScheduleIntent>,
        context: &ScheduledActionContext,
        now: OffsetDateTime,
    ) -> Result<String>;

    async fn execute_scoped_scheduled_channel_send(
        &self,
        goal: &StewardshipGoal,
        follow_up: &FollowUpTask,
        trigger: &WatchTrigger,
        schedule_intent: &ScheduleIntent,
        context: &ScheduledActionContext,
        now: OffsetDateTime,
    ) -> Result<ScheduledAutomationRun>;

    async fn execute_scoped_scheduled_tool_execution(
        &self,
        goal: &StewardshipGoal,
        follow_up: &FollowUpTask,
        trigger: &WatchTrigger,
        schedule_intent: &ScheduleIntent,
        context: &ScheduledActionContext,
        now: OffsetDateTime,
    ) -> Result<ScheduledAutomationRun>;
}

pub use crate::stewardship::snapshot::ParsedScheduleIntent;

pub(crate) async fn preview_schedule_snapshot(
    store: &(impl StewardshipStorePort + ?Sized),
    request: PreviewScheduleRequest,
) -> Result<Option<ScheduleRunPreviewSnapshot>> {
    let schedule_intent_id = ScheduleIntentId(Uuid::parse_str(&request.schedule_intent_id)?);
    let Some(intent) = store.get_schedule_intent(&schedule_intent_id).await? else {
        return Ok(None);
    };
    let trigger = find_related_recurring_trigger(store, &intent, &schedule_intent_id).await?;
    let preview = build_schedule_run_preview(
        &intent,
        trigger.as_ref(),
        request.now,
        intent.missed_run_policy,
        intent.retry_policy,
    )?;
    build_schedule_run_preview_snapshot(preview).map(Some)
}

pub(crate) async fn list_upcoming_schedule_snapshots(
    store: &(impl StewardshipStorePort + ?Sized),
    request: ListUpcomingSchedulesRequest,
) -> Result<Vec<ScheduleRunPreviewSnapshot>> {
    let limit = request.limit.max(1);
    let intents = store
        .list_schedule_intents(&request.workspace_id, None, limit)
        .await?;
    let mut previews = Vec::new();
    for intent in intents {
        let trigger =
            find_related_recurring_trigger(store, &intent, &intent.schedule_intent_id).await?;
        previews.push(build_schedule_run_preview(
            &intent,
            trigger.as_ref(),
            request.now,
            intent.missed_run_policy,
            intent.retry_policy,
        )?);
    }
    previews.sort_by_key(|preview| preview.next_due_at);
    previews
        .into_iter()
        .take(limit)
        .map(build_schedule_run_preview_snapshot)
        .collect()
}

pub(crate) async fn reject_schedule_intent_snapshot(
    store: &(impl StewardshipStorePort + ?Sized),
    request: RejectScheduleIntentRequest,
    now: OffsetDateTime,
) -> Result<Option<ScheduleIntentSnapshot>> {
    let schedule_intent_id = ScheduleIntentId(Uuid::parse_str(&request.schedule_intent_id)?);
    let Some(mut intent) = store.get_schedule_intent(&schedule_intent_id).await? else {
        return Ok(None);
    };
    intent.reject(request.review_note, now);
    build_schedule_intent_snapshot(store.upsert_schedule_intent(intent).await?).map(Some)
}

pub(crate) async fn execute_due_scheduled_automation_runs(
    store: &(dyn StewardshipStorePort + Send + Sync),
    handoff: &dyn ScheduledAutomationHandoff,
    request: ExecuteScheduledAutomationRunsRequest,
) -> Result<ScheduledAutomationExecution> {
    let runtime = crate::scheduler::config::SchedulerRuntimeConfig::manual_automation_defaults();
    execute_configured_scheduled_automation_runs(
        store,
        handoff,
        ConfiguredScheduledAutomationRequest {
            workspace_id: Some(request.workspace_id),
            holder_id: format!("{}:scheduled-automation", runtime.holder_id),
            now: request.now,
            worker: SchedulerWorkerConfig {
                batch_limit: request.limit.clamp(1, 100),
                ..runtime.scheduled_automations
            },
            retry: runtime.retry,
        },
    )
    .await
}

pub(crate) async fn execute_configured_scheduled_automation_runs(
    store: &(dyn StewardshipStorePort + Send + Sync),
    handoff: &dyn ScheduledAutomationHandoff,
    request: ConfiguredScheduledAutomationRequest,
) -> Result<ScheduledAutomationExecution> {
    if !request.worker.enabled {
        return Ok(ScheduledAutomationExecution {
            inspected_count: 0,
            deduped_count: 0,
            missed_count: 0,
            claimed_count: 0,
            retry_scheduled_count: 0,
            dead_lettered_count: 0,
            recovery_required_count: 0,
            reconciled_count: 0,
            stale_fence_count: 0,
            runs: Vec::new(),
        });
    }
    let recovery = store
        .recover_expired_scheduled_automation_runs(ScheduledAutomationRecoveryRequest {
            now: request.now,
            limit: request.worker.batch_limit,
        })
        .await?;
    let mut execution = ScheduledAutomationExecution {
        inspected_count: 0,
        deduped_count: 0,
        missed_count: 0,
        claimed_count: 0,
        retry_scheduled_count: 0,
        dead_lettered_count: recovery.dead_lettered_count,
        recovery_required_count: recovery.recovery_required_count,
        reconciled_count: recovery.reconciled_count,
        stale_fence_count: 0,
        runs: Vec::new(),
    };
    let mut remaining = request.worker.batch_limit;
    while remaining > 0 {
        let claim_at = request.now.max(OffsetDateTime::now_utc());
        let mut claimed = store
            .claim_scheduled_automation_runs(ScheduledAutomationClaimRequest {
                workspace_id: request.workspace_id.clone(),
                holder_id: request.holder_id.clone(),
                due_before: request.now,
                now: claim_at,
                limit: 1,
                max_attempts: request.retry.max_attempts,
                lease_ttl: request.worker.lease_ttl,
                execution_timeout: request.worker.execution_timeout,
            })
            .await?;
        let Some(claimed) = claimed.pop() else {
            break;
        };
        remaining -= 1;
        execution.inspected_count += 1;
        execution.claimed_count += 1;
        if claimed
            .run
            .degraded_reason
            .starts_with("schedule.run.missed")
        {
            execution.missed_count += 1;
        }
        let context = ScheduledActionContext {
            run_id: claimed.run.scheduled_automation_run_id.clone(),
            action_identity: claimed.execution.action_identity.clone(),
            claim: claimed.claim.clone(),
        };
        let follow_up = store.get_follow_up(&claimed.run.follow_up_task_id).await?;
        let goal = store.get_goal(&claimed.run.goal_id).await?;
        let schedule_intent = match claimed.run.origin_schedule_intent_id.as_ref() {
            Some(id) => store.get_schedule_intent(id).await?,
            None => None,
        };
        let dependency_error = if follow_up.is_none() {
            Some("scheduled automation follow-up is missing")
        } else if goal.is_none() {
            Some("scheduled automation goal is missing")
        } else if claimed.run.origin_schedule_intent_id.is_some() && schedule_intent.is_none() {
            Some("scheduled automation schedule intent is missing")
        } else {
            None
        };
        let started_at = claim_at.max(OffsetDateTime::now_utc());
        if store
            .begin_scheduled_automation_action(claimed.claim.clone(), started_at)
            .await?
            != SchedulerMutationOutcome::Applied
        {
            execution.stale_fence_count += 1;
            continue;
        }

        let dispatched = async {
            let trigger = claimed_trigger(&claimed.run, store).await?;
            if matches!(
                trigger.scheduler_gate_policy,
                SchedulerGatePolicy::Paused | SchedulerGatePolicy::Throttled
            ) {
                let mut outcome = claimed.run.clone();
                outcome.state = ScheduledAutomationRunState::Blocked;
                outcome.autonomy_decision_kind = "BLOCKED".to_owned();
                outcome.scheduler_gate_policy = trigger.scheduler_gate_policy.as_str().to_owned();
                outcome.scheduler_gate_reason = trigger
                    .scheduler_gate_reason
                    .as_ref()
                    .map(|reason| reason.as_str().to_owned())
                    .unwrap_or_else(|| "UNKNOWN".to_owned());
                let blocked_reason = format!(
                    "scheduler gate {} blocked scheduled automation",
                    trigger.scheduler_gate_policy.as_str()
                );
                outcome.blocked_reason = blocked_reason.clone();
                outcome.degraded_reason = blocked_reason;
                outcome.updated_at = started_at;
                Ok(outcome)
            } else if let Some(reason) = dependency_error {
                let mut outcome = claimed.run.clone();
                outcome.state = ScheduledAutomationRunState::Blocked;
                outcome.blocked_reason = reason.to_owned();
                outcome.autonomy_decision_kind = "BLOCKED".to_owned();
                outcome.updated_at = started_at;
                Ok(outcome)
            } else {
                let follow_up = follow_up.expect("checked follow-up");
                let goal = goal.expect("checked goal");
                match claimed.run.kind {
                    ScheduledAutomationRunKind::ObserveOnly => {
                        let mut outcome = claimed.run.clone();
                        outcome.state = if claimed
                            .run
                            .degraded_reason
                            .starts_with("schedule.run.missed")
                            && schedule_intent.as_ref().is_some_and(|intent| {
                                intent.missed_run_policy != ScheduleMissedRunPolicy::RunLatestOnly
                            }) {
                            ScheduledAutomationRunState::Degraded
                        } else {
                            ScheduledAutomationRunState::Observed
                        };
                        outcome.autonomy_decision_kind = "OBSERVE_ONLY".to_owned();
                        outcome.updated_at = started_at;
                        Ok(outcome)
                    }
                    ScheduledAutomationRunKind::DraftOnly => {
                        let draft = handoff
                            .execute_scheduled_draft_resume(
                                &context,
                                follow_up.clone(),
                                goal.clone(),
                                DraftFollowUpResumeRequest {
                                    follow_up_task_id: follow_up.follow_up_task_id.0.to_string(),
                                    operator_reason: format!(
                                        "scheduled automation trigger {} run {}",
                                        claimed.run.watch_trigger_id.0,
                                        claimed.run.trigger_run_count
                                    ),
                                },
                            )
                            .await?;
                        let mut outcome = claimed.run.clone();
                        outcome.autonomy_decision_kind = draft.autonomy_decision_kind;
                        outcome.updated_at = started_at;
                        if draft.status == "DRAFT_CREATED" {
                            outcome.state = ScheduledAutomationRunState::DraftCreated;
                            outcome.draft_task_id = Some(draft.draft_task_id);
                        } else {
                            outcome.state = ScheduledAutomationRunState::Blocked;
                            outcome.blocked_reason = draft.blocked_reason;
                        }
                        Ok(outcome)
                    }
                    ScheduledAutomationRunKind::ApprovalRequired => {
                        let approval_request_id = handoff
                            .create_scheduled_automation_approval_request(
                                &goal,
                                &follow_up,
                                &trigger,
                                schedule_intent.as_ref(),
                                &context,
                                started_at,
                            )
                            .await?;
                        let mut outcome = claimed.run.clone();
                        outcome.state = ScheduledAutomationRunState::ApprovalPending;
                        outcome.autonomy_decision_kind = "REQUIRES_APPROVAL".to_owned();
                        outcome.approval_request_id = Some(approval_request_id);
                        outcome.updated_at = started_at;
                        Ok(outcome)
                    }
                    ScheduledAutomationRunKind::ScopedChannelSend => {
                        handoff
                            .execute_scoped_scheduled_channel_send(
                                &goal,
                                &follow_up,
                                &trigger,
                                schedule_intent.as_ref().expect("checked schedule intent"),
                                &context,
                                started_at,
                            )
                            .await
                    }
                    ScheduledAutomationRunKind::ScopedToolExecution => {
                        handoff
                            .execute_scoped_scheduled_tool_execution(
                                &goal,
                                &follow_up,
                                &trigger,
                                schedule_intent.as_ref().expect("checked schedule intent"),
                                &context,
                                started_at,
                            )
                            .await
                    }
                }
            }
        };
        let heartbeat_claim = context.claim.clone();
        let lease_ttl = request.worker.lease_ttl;
        let dispatched = match run_with_lease_heartbeat(
            lease_ttl,
            move |heartbeat_now| {
                let heartbeat_now = heartbeat_now.max(started_at);
                let claim = heartbeat_claim.clone();
                async move {
                    store
                        .renew_scheduled_automation_lease(ScheduledAutomationLeaseRenewRequest {
                            claim,
                            now: heartbeat_now,
                            renewed_until: heartbeat_now + lease_ttl,
                        })
                        .await
                }
            },
            dispatched,
        )
        .await
        {
            LeaseBoundWorkOutcome::Completed(result) => result,
            LeaseBoundWorkOutcome::LeaseLost => {
                execution.stale_fence_count += 1;
                execution.recovery_required_count += 1;
                continue;
            }
            LeaseBoundWorkOutcome::HeartbeatFailed(error) => Err(error),
        };

        let finished_at = started_at.max(OffsetDateTime::now_utc());
        match dispatched {
            Ok(mut outcome) => {
                outcome.scheduled_automation_run_id = context.run_id.clone();
                outcome.dedupe_key = claimed.run.dedupe_key.clone();
                outcome.trigger_run_count = claimed.run.trigger_run_count;
                outcome.updated_at = finished_at;
                let mutation = store
                    .complete_scheduled_automation_run(ScheduledAutomationCompletionRequest {
                        claim: context.claim.clone(),
                        completed_at: finished_at,
                        outcome: outcome.clone(),
                    })
                    .await?;
                if mutation == SchedulerMutationOutcome::Applied {
                    execution.runs.push(outcome);
                } else {
                    execution.stale_fence_count += 1;
                }
            }
            Err(error) => {
                let is_tool = claimed.run.kind == ScheduledAutomationRunKind::ScopedToolExecution;
                let disposition = if is_tool {
                    SchedulerRetryDisposition::RecoveryRequired
                } else if context.claim.attempt_no < claimed.execution.max_attempts {
                    SchedulerRetryDisposition::RetryScheduled
                } else {
                    SchedulerRetryDisposition::DeadLettered
                };
                let sanitized_error = sanitize_scheduler_error(&error.to_string());
                let mutation = store
                    .fail_scheduled_automation_run(ScheduledAutomationFailureRequest {
                        claim: context.claim.clone(),
                        failed_at: finished_at,
                        retry_policy: schedule_intent
                            .as_ref()
                            .map(|intent| intent.retry_policy)
                            .unwrap_or(ScheduleRetryPolicy::RetryWithBackoff),
                        error_code: if is_tool {
                            "scheduled_tool_outcome_unknown".to_owned()
                        } else {
                            "scheduled_action_failed".to_owned()
                        },
                        sanitized_error,
                        failure_class: if is_tool {
                            SchedulerFailureClass::OutcomeUnknown
                        } else {
                            SchedulerFailureClass::RetryableDependency
                        },
                        retry_disposition: disposition,
                        next_attempt_at: (disposition == SchedulerRetryDisposition::RetryScheduled)
                            .then(|| retry_due_at_for_uuid(
                                &claimed.run.scheduled_automation_run_id.0,
                                context.claim.attempt_no,
                                finished_at,
                                &request.retry,
                            )),
                        recovery_note: is_tool.then(|| {
                            "tool action started without terminal evidence; operator reconciliation required"
                                .to_owned()
                        }),
                    })
                    .await?;
                if mutation == SchedulerMutationOutcome::Applied {
                    match disposition {
                        SchedulerRetryDisposition::RetryScheduled => {
                            execution.retry_scheduled_count += 1
                        }
                        SchedulerRetryDisposition::DeadLettered => {
                            execution.dead_lettered_count += 1
                        }
                        SchedulerRetryDisposition::RecoveryRequired => {
                            execution.recovery_required_count += 1
                        }
                        SchedulerRetryDisposition::NoRetry => {}
                    }
                } else {
                    execution.stale_fence_count += 1;
                }
            }
        }
    }
    Ok(execution)
}

async fn claimed_trigger(
    run: &ScheduledAutomationRun,
    store: &(dyn StewardshipStorePort + Send + Sync),
) -> Result<WatchTrigger> {
    store
        .get_watch_trigger(&run.watch_trigger_id)
        .await?
        .ok_or_else(|| anyhow!("scheduled automation trigger is missing"))
}

pub(crate) fn build_scheduled_automation_reservation(
    trigger: &WatchTrigger,
    follow_up: &FollowUpTask,
    schedule_intent: Option<&ScheduleIntent>,
    now: OffsetDateTime,
) -> ScheduledAutomationRun {
    let kind = match schedule_intent.map(|intent| &intent.required_autonomy_level) {
        Some(AutonomyLevel::DraftOnly) => ScheduledAutomationRunKind::DraftOnly,
        Some(AutonomyLevel::AskBeforeAction) => ScheduledAutomationRunKind::ApprovalRequired,
        Some(AutonomyLevel::ScopedAutoAction)
            if schedule_intent
                .and_then(|intent| intent.target_channel_id.as_ref())
                .is_some() =>
        {
            ScheduledAutomationRunKind::ScopedChannelSend
        }
        Some(AutonomyLevel::ScopedAutoAction) => ScheduledAutomationRunKind::ScopedToolExecution,
        Some(AutonomyLevel::ObserveOnly) | None => ScheduledAutomationRunKind::ObserveOnly,
    };
    ScheduledAutomationRun {
        scheduled_automation_run_id: ScheduledAutomationRunId(Uuid::new_v4()),
        workspace_id: schedule_intent
            .map(|intent| intent.workspace_id.clone())
            .unwrap_or_else(|| crate::build_bootstrap_workspace().0),
        goal_id: trigger.goal_id.clone(),
        follow_up_task_id: follow_up.follow_up_task_id.clone(),
        watch_trigger_id: trigger.watch_trigger_id.clone(),
        origin_schedule_intent_id: trigger.origin_schedule_intent_id.clone(),
        trigger_run_count: trigger.run_count,
        kind,
        state: ScheduledAutomationRunState::Pending,
        dedupe_key: scheduled_automation_dedupe_key(trigger),
        action_summary: schedule_intent
            .map(|intent| intent.action_summary.clone())
            .unwrap_or_else(|| follow_up.action_summary.clone()),
        autonomy_level: schedule_intent
            .map(|intent| intent.required_autonomy_level.as_str().to_owned())
            .unwrap_or_else(|| "OBSERVE_ONLY".to_owned()),
        autonomy_decision_kind: "PENDING".to_owned(),
        scheduler_gate_policy: trigger.scheduler_gate_policy.as_str().to_owned(),
        scheduler_gate_reason: trigger
            .scheduler_gate_reason
            .as_ref()
            .map(|reason| reason.as_str().to_owned())
            .unwrap_or_else(|| "UNKNOWN".to_owned()),
        prompt_guard_verdict: schedule_intent
            .map(|intent| intent.prompt_guard_verdict.clone())
            .unwrap_or_else(|| "ALLOW".to_owned()),
        approval_request_id: None,
        delivery_attempt_id: None,
        tool_call_id: None,
        draft_task_id: None,
        audit_event_id: None,
        blocked_reason: String::new(),
        degraded_reason: trigger.degraded_reason.clone(),
        created_at: now,
        updated_at: now,
    }
}
pub(crate) fn scheduled_automation_dedupe_key(trigger: &WatchTrigger) -> String {
    format!(
        "WATCH_TRIGGER:{}:RUN:{}",
        trigger.watch_trigger_id.0, trigger.run_count
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_scheduled_automation_run(
    goal: &StewardshipGoal,
    follow_up: &FollowUpTask,
    trigger: &WatchTrigger,
    schedule_intent: Option<&ScheduleIntent>,
    kind: ScheduledAutomationRunKind,
    state: ScheduledAutomationRunState,
    dedupe_key: &str,
    autonomy_decision_kind: &str,
    approval_request_id: Option<String>,
    delivery_attempt_id: Option<String>,
    tool_call_id: Option<String>,
    draft_task_id: Option<String>,
    audit_event_id: Option<String>,
    blocked_reason: String,
    degraded_reason: String,
    now: OffsetDateTime,
) -> ScheduledAutomationRun {
    ScheduledAutomationRun {
        scheduled_automation_run_id: zen_agent_domain::ScheduledAutomationRunId(Uuid::new_v4()),
        workspace_id: schedule_intent
            .map(|intent| intent.workspace_id.clone())
            .unwrap_or_else(|| crate::build_bootstrap_workspace().0),
        goal_id: goal.goal_id.clone(),
        follow_up_task_id: follow_up.follow_up_task_id.clone(),
        watch_trigger_id: trigger.watch_trigger_id.clone(),
        origin_schedule_intent_id: trigger.origin_schedule_intent_id.clone(),
        trigger_run_count: trigger.run_count,
        kind,
        state,
        dedupe_key: dedupe_key.to_owned(),
        action_summary: schedule_intent
            .map(|intent| intent.action_summary.clone())
            .unwrap_or_else(|| follow_up.action_summary.clone()),
        autonomy_level: schedule_intent
            .map(|intent| intent.required_autonomy_level.as_str().to_owned())
            .unwrap_or_else(|| "OBSERVE_ONLY".to_owned()),
        autonomy_decision_kind: autonomy_decision_kind.to_owned(),
        scheduler_gate_policy: trigger.scheduler_gate_policy.as_str().to_owned(),
        scheduler_gate_reason: trigger
            .scheduler_gate_reason
            .as_ref()
            .map(|reason| reason.as_str().to_owned())
            .unwrap_or_else(|| "UNKNOWN".to_owned()),
        prompt_guard_verdict: schedule_intent
            .map(|intent| intent.prompt_guard_verdict.clone())
            .unwrap_or_else(|| "ALLOW".to_owned()),
        approval_request_id,
        delivery_attempt_id,
        tool_call_id,
        draft_task_id,
        audit_event_id,
        blocked_reason,
        degraded_reason,
        created_at: now,
        updated_at: now,
    }
}

async fn find_related_recurring_trigger(
    store: &(impl StewardshipStorePort + ?Sized),
    intent: &ScheduleIntent,
    schedule_intent_id: &ScheduleIntentId,
) -> Result<Option<WatchTrigger>> {
    let Some(goal_id) = intent.goal_id.as_ref() else {
        return Ok(None);
    };
    Ok(store
        .list_watch_triggers_for_goal(goal_id, 100)
        .await?
        .into_iter()
        .find(|trigger| {
            trigger.origin_schedule_intent_id.as_ref() == Some(schedule_intent_id)
                && trigger.state != WatchTriggerState::Canceled
        }))
}

pub(crate) fn build_schedule_run_preview(
    intent: &ScheduleIntent,
    trigger: Option<&WatchTrigger>,
    now: OffsetDateTime,
    missed_run_policy: ScheduleMissedRunPolicy,
    retry_policy: ScheduleRetryPolicy,
) -> Result<ScheduleRunPreview> {
    let calculator = RecurrenceCalculator;
    let persisted_due = trigger
        .and_then(|value| value.next_due_at.or(value.due_at))
        .unwrap_or(intent.next_due_at);
    let missed = calculator.evaluate_missed_runs(
        &intent.recurrence,
        &intent.timezone,
        persisted_due,
        now,
        missed_run_policy,
    )?;
    let next_due_at = if persisted_due > now {
        persisted_due
    } else {
        missed.next_due_at
    };
    let upcoming_due_at = calculator
        .upcoming(&intent.recurrence, &intent.timezone, now, 3)?
        .into_iter()
        .map(|value| value.scheduled_at)
        .collect();

    let scheduler_gate_policy = trigger
        .map(|trigger| trigger.scheduler_gate_policy.clone())
        .unwrap_or(SchedulerGatePolicy::Normal);
    let scheduler_gate_reason = trigger.and_then(|trigger| trigger.scheduler_gate_reason.clone());
    let blocked_reason = trigger
        .and_then(|trigger| {
            if trigger.scheduler_gate_policy == SchedulerGatePolicy::Paused
                && !trigger.degraded_reason.trim().is_empty()
            {
                Some(trigger.degraded_reason.clone())
            } else if trigger.scheduler_gate_policy == SchedulerGatePolicy::Paused {
                Some("scheduler gate paused".to_owned())
            } else {
                None
            }
        })
        .unwrap_or_default();
    let degraded_reason = trigger
        .and_then(|trigger| {
            if !trigger.degraded_reason.trim().is_empty()
                && trigger.scheduler_gate_policy != SchedulerGatePolicy::Paused
            {
                Some(trigger.degraded_reason.clone())
            } else {
                None
            }
        })
        .unwrap_or_default();
    let missed_run_outcome = format!(
        "action={} scanned_count={} truncated={}",
        missed.action.as_str(),
        missed.scanned_count,
        missed.truncated,
    );

    let preview = ScheduleRunPreview {
        schedule_intent_id: intent.schedule_intent_id.clone(),
        watch_trigger_id: trigger.map(|trigger| trigger.watch_trigger_id.clone()),
        workspace_id: intent.workspace_id.clone(),
        goal_id: intent.goal_id.clone(),
        action_summary: intent.action_summary.clone(),
        recurrence_summary: intent.recurrence.summary(),
        timezone: intent.timezone.clone(),
        next_due_at,
        upcoming_due_at,
        scheduler_gate_policy,
        scheduler_gate_reason,
        missed_run_policy,
        missed_run_outcome,
        retry_policy,
        retry_posture: "no retry scheduled in preview".to_owned(),
        reason_code: ScheduleRunReasonCode::PreviewReady,
        blocked_reason,
        degraded_reason,
        side_effects: "none".to_owned(),
        redaction_marker: "names_only".to_owned(),
    };
    preview.validate(now)?;
    Ok(preview)
}

#[allow(dead_code)]
pub(crate) fn compute_next_due_after(
    recurrence: &ScheduleIntentRecurrence,
    after: OffsetDateTime,
) -> Result<OffsetDateTime> {
    Ok(RecurrenceCalculator
        .next_after(recurrence, "UTC", after)?
        .scheduled_at)
}

pub(crate) fn parse_schedule_intent_text(
    source_text: &str,
    now: OffsetDateTime,
) -> ParsedScheduleIntent {
    let trimmed = source_text.trim();
    let normalized = trimmed.to_lowercase();
    let tokens = trimmed.split_whitespace().collect::<Vec<_>>();
    let lower_tokens = normalized.split_whitespace().collect::<Vec<_>>();

    let parsed = if lower_tokens.first() == Some(&"daily") {
        parse_daily(&tokens, &lower_tokens, now)
    } else if lower_tokens.first() == Some(&"weekly") {
        parse_weekly(&tokens, &lower_tokens, now)
    } else if lower_tokens.first() == Some(&"monthly") {
        parse_monthly(&tokens, &lower_tokens, now)
    } else if lower_tokens.first() == Some(&"cron") {
        parse_cron(&tokens, now)
    } else {
        Err("ambiguous schedule: unsupported recurrence".to_owned())
    };

    match parsed {
        Ok(mut parsed) => {
            parsed.action_summary = infer_action_summary(trimmed);
            parsed
        }
        Err(reason) => clarification_result(trimmed, now, reason),
    }
}

fn parse_daily(
    tokens: &[&str],
    lower_tokens: &[&str],
    now: OffsetDateTime,
) -> Result<ParsedScheduleIntent, String> {
    let at_index = find_token(lower_tokens, "at")
        .ok_or_else(|| "ambiguous schedule: daily recurrence requires `at HH:MM`".to_owned())?;
    let (hour, minute) = parse_clock(tokens.get(at_index + 1).copied())
        .map_err(|err| format!("ambiguous schedule: {err}"))?;
    let timezone = parse_timezone_token(tokens.get(at_index + 2).copied()).unwrap_or("UTC");
    calculated_parsed_result(
        ScheduleIntentRecurrence::Daily { hour, minute },
        timezone,
        now,
    )
}

fn parse_weekly(
    tokens: &[&str],
    lower_tokens: &[&str],
    now: OffsetDateTime,
) -> Result<ParsedScheduleIntent, String> {
    let weekday = lower_tokens
        .get(1)
        .and_then(|value| weekday_number(value))
        .ok_or_else(|| "ambiguous schedule: weekly recurrence requires weekday".to_owned())?;
    let at_index = find_token(lower_tokens, "at")
        .ok_or_else(|| "ambiguous schedule: weekly recurrence requires `at HH:MM`".to_owned())?;
    let (hour, minute) = parse_clock(tokens.get(at_index + 1).copied())
        .map_err(|err| format!("ambiguous schedule: {err}"))?;
    let timezone = parse_timezone_token(tokens.get(at_index + 2).copied()).unwrap_or("UTC");
    calculated_parsed_result(
        ScheduleIntentRecurrence::Weekly {
            weekday,
            hour,
            minute,
        },
        timezone,
        now,
    )
}

fn parse_monthly(
    tokens: &[&str],
    lower_tokens: &[&str],
    now: OffsetDateTime,
) -> Result<ParsedScheduleIntent, String> {
    if lower_tokens.get(1) != Some(&"day") {
        return Err("ambiguous schedule: monthly recurrence requires `day N`".to_owned());
    }
    let day_of_month = tokens
        .get(2)
        .ok_or_else(|| "ambiguous schedule: monthly day missing".to_owned())?
        .parse::<u8>()
        .map_err(|_| "ambiguous schedule: monthly day invalid".to_owned())?;
    let at_index = find_token(lower_tokens, "at")
        .ok_or_else(|| "ambiguous schedule: monthly recurrence requires `at HH:MM`".to_owned())?;
    let (hour, minute) = parse_clock(tokens.get(at_index + 1).copied())
        .map_err(|err| format!("ambiguous schedule: {err}"))?;
    let timezone = parse_timezone_token(tokens.get(at_index + 2).copied()).unwrap_or("UTC");
    calculated_parsed_result(
        ScheduleIntentRecurrence::Monthly {
            day_of_month,
            hour,
            minute,
        },
        timezone,
        now,
    )
}

fn parse_cron(tokens: &[&str], now: OffsetDateTime) -> Result<ParsedScheduleIntent, String> {
    if tokens.len() < 6 {
        return Err("ambiguous schedule: cron recurrence requires five fields".to_owned());
    }
    let expression = tokens[1..6].join(" ");
    let optional_timezone = tokens.get(6).copied();
    if optional_timezone.is_some_and(|value| {
        !looks_like_timezone_token(value) && looks_like_extra_cron_field(value)
    }) {
        return Err("ambiguous schedule: cron recurrence requires exactly five fields".to_owned());
    }
    let timezone = parse_timezone_token(optional_timezone).unwrap_or("UTC");
    calculated_parsed_result(ScheduleIntentRecurrence::Cron { expression }, timezone, now)
}

fn calculated_parsed_result(
    recurrence: ScheduleIntentRecurrence,
    timezone: &str,
    now: OffsetDateTime,
) -> Result<ParsedScheduleIntent, String> {
    let timezone = normalize_schedule_timezone(timezone)
        .map_err(|error| format!("ambiguous schedule: {error}"))?;
    let next_due_at = RecurrenceCalculator
        .next_after(&recurrence, &timezone, now)
        .map_err(|error| format!("ambiguous schedule: {error}"))?
        .scheduled_at;
    Ok(parsed_result(recurrence, &timezone, next_due_at))
}

fn parsed_result(
    recurrence: ScheduleIntentRecurrence,
    timezone: &str,
    next_due_at: OffsetDateTime,
) -> ParsedScheduleIntent {
    ParsedScheduleIntent {
        recurrence_kind: recurrence.kind().to_owned(),
        recurrence_summary: recurrence.summary(),
        recurrence,
        timezone: timezone.to_owned(),
        next_due_at,
        action_summary: String::new(),
        state: "PENDING_REVIEW".to_owned(),
        review_note: if timezone == "UTC" {
            "timezone defaulted to UTC when not specified or explicitly UTC".to_owned()
        } else {
            String::new()
        },
        ambiguous_reason: String::new(),
    }
}

fn clarification_result(
    source_text: &str,
    now: OffsetDateTime,
    reason: String,
) -> ParsedScheduleIntent {
    let recurrence = ScheduleIntentRecurrence::Cron {
        expression: "0 0 * * *".to_owned(),
    };
    ParsedScheduleIntent {
        recurrence_kind: recurrence.kind().to_owned(),
        recurrence_summary: recurrence.summary(),
        recurrence,
        timezone: "UTC".to_owned(),
        next_due_at: now + Duration::days(1),
        action_summary: infer_action_summary(source_text),
        state: "CLARIFICATION_NEEDED".to_owned(),
        review_note: reason.clone(),
        ambiguous_reason: reason,
    }
}

fn find_token(tokens: &[&str], expected: &str) -> Option<usize> {
    tokens.iter().position(|token| *token == expected)
}

fn parse_clock(value: Option<&str>) -> Result<(u8, u8)> {
    let value = value.ok_or_else(|| anyhow!("time is missing"))?;
    let (hour, minute) = value
        .split_once(':')
        .ok_or_else(|| anyhow!("time must use HH:MM"))?;
    let hour = hour.parse::<u8>()?;
    let minute = minute.parse::<u8>()?;
    if hour > 23 || minute > 59 {
        return Err(anyhow!("time is out of range"));
    }
    Ok((hour, minute))
}

fn parse_timezone_token(value: Option<&str>) -> Option<&str> {
    value.filter(|value| is_supported_timezone(value) || looks_like_timezone_token(value))
}

fn looks_like_timezone_token(value: &str) -> bool {
    value.eq_ignore_ascii_case("UTC")
        || value.contains('/')
        || value.starts_with('+')
        || value.starts_with('-')
}

fn looks_like_extra_cron_field(value: &str) -> bool {
    value.parse::<u16>().is_ok()
        || value
            .chars()
            .any(|character| matches!(character, '*' | ',' | '/' | '?' | '#' | '+'))
        || matches!(
            value.to_ascii_uppercase().as_str(),
            "JAN"
                | "FEB"
                | "MAR"
                | "APR"
                | "MAY"
                | "JUN"
                | "JUL"
                | "AUG"
                | "SEP"
                | "OCT"
                | "NOV"
                | "DEC"
                | "SUN"
                | "MON"
                | "TUE"
                | "WED"
                | "THU"
                | "FRI"
                | "SAT"
        )
}

fn is_supported_timezone(value: &str) -> bool {
    normalize_schedule_timezone(value).is_ok()
}

fn weekday_number(value: &str) -> Option<u8> {
    match value {
        "monday" => Some(1),
        "tuesday" => Some(2),
        "wednesday" => Some(3),
        "thursday" => Some(4),
        "friday" => Some(5),
        "saturday" => Some(6),
        "sunday" => Some(7),
        _ => None,
    }
}

fn infer_action_summary(source_text: &str) -> String {
    let trimmed = source_text.trim();
    if trimmed.is_empty() {
        "scheduled action".to_owned()
    } else {
        trimmed.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::datetime;
    use zen_agent_domain::{ScheduleIntentTargetAction, SchedulerGateReason, StewardshipGoalId};

    #[test]
    fn parser_extracts_daily_weekly_monthly_and_cron_baselines() -> Result<()> {
        let now = datetime!(2026-05-17 00:00 UTC);

        let daily =
            parse_schedule_intent_text("daily at 09:00 Asia/Shanghai draft project report", now);
        assert_eq!(daily.recurrence_summary, "DAILY 09:00");
        assert_eq!(daily.timezone, "Asia/Shanghai");
        assert_eq!(daily.state, "PENDING_REVIEW");

        let weekly = parse_schedule_intent_text("weekly friday at 17:30 UTC audit repository", now);
        assert_eq!(weekly.recurrence_summary, "WEEKLY 5 17:30");

        let monthly =
            parse_schedule_intent_text("monthly day 1 at 09:00 +08:00 summarize goals", now);
        assert_eq!(monthly.recurrence_summary, "MONTHLY 1 09:00");

        let cron = parse_schedule_intent_text("cron 0 9 * * 1 UTC draft weekly report", now);
        assert_eq!(cron.recurrence_summary, "CRON 0 9 * * 1");
        assert_eq!(cron.timezone, "UTC");
        Ok(())
    }

    #[test]
    fn parser_marks_ambiguous_schedule_for_clarification() {
        let parsed = parse_schedule_intent_text(
            "remind me tomorrow sometime",
            datetime!(2026-05-17 00:00 UTC),
        );

        assert!(parsed.ambiguous_reason.contains("ambiguous"));
        assert_eq!(parsed.state, "CLARIFICATION_NEEDED");
    }

    #[test]
    fn recurrence_daily_next_due_is_strictly_after_now() -> Result<()> {
        let now = datetime!(2026-05-17 09:00 UTC);
        let next =
            compute_next_due_after(&ScheduleIntentRecurrence::Daily { hour: 9, minute: 0 }, now)?;
        assert_eq!(next, datetime!(2026-05-18 09:00 UTC));
        Ok(())
    }

    #[test]
    fn recurrence_weekly_monthly_and_simple_cron_compute_next_due() -> Result<()> {
        let now = datetime!(2026-05-17 10:00 UTC);
        let weekly = compute_next_due_after(
            &ScheduleIntentRecurrence::Weekly {
                weekday: 5,
                hour: 17,
                minute: 30,
            },
            now,
        )?;
        assert_eq!(weekly, datetime!(2026-05-22 17:30 UTC));

        let monthly = compute_next_due_after(
            &ScheduleIntentRecurrence::Monthly {
                day_of_month: 1,
                hour: 9,
                minute: 0,
            },
            now,
        )?;
        assert_eq!(monthly, datetime!(2026-06-01 09:00 UTC));

        let cron = compute_next_due_after(
            &ScheduleIntentRecurrence::Cron {
                expression: "0 9 * * 1".to_owned(),
            },
            now,
        )?;
        assert_eq!(cron, datetime!(2026-05-18 09:00 UTC));

        let stepped = compute_next_due_after(
            &ScheduleIntentRecurrence::Cron {
                expression: "*/5 9 * * 1".to_owned(),
            },
            now,
        )?;
        assert_eq!(stepped, datetime!(2026-05-18 09:00 UTC));
        Ok(())
    }

    #[test]
    fn schedule_preview_builder_projects_next_run_without_side_effects() -> Result<()> {
        let now = OffsetDateTime::UNIX_EPOCH;
        let intent = ScheduleIntent::new(
            ScheduleIntentId(Uuid::from_u128(1)),
            "workspace-1",
            Some(StewardshipGoalId(Uuid::from_u128(2))),
            "",
            "daily status report",
            ScheduleIntentRecurrence::Daily { hour: 9, minute: 0 },
            "UTC",
            now + Duration::hours(1),
            ScheduleIntentTargetAction::DraftReport,
            Some("channel.email.primary".to_owned()),
            vec!["native.echo".to_owned()],
            AutonomyLevel::DraftOnly,
            "daily at 09:00 UTC status report",
            "ALLOW",
            now,
        );

        let preview = build_schedule_run_preview(
            &intent,
            None,
            now,
            ScheduleMissedRunPolicy::RunLatestOnly,
            ScheduleRetryPolicy::DegradeAfterLimit,
        )?;

        assert_eq!(preview.workspace_id, "workspace-1");
        assert_eq!(preview.reason_code, ScheduleRunReasonCode::PreviewReady);
        assert_eq!(preview.side_effects, "none");
        assert_eq!(
            preview.missed_run_outcome,
            "action=NONE scanned_count=0 truncated=false"
        );
        assert_eq!(preview.retry_posture, "no retry scheduled in preview");
        assert!(preview.next_due_at > now);
        assert_eq!(preview.upcoming_due_at.len(), 3);
        Ok(())
    }

    #[test]
    fn schedule_preview_builder_reports_paused_gate_without_firing_trigger() -> Result<()> {
        let now = OffsetDateTime::UNIX_EPOCH;
        let goal_id = StewardshipGoalId(Uuid::from_u128(2));
        let intent_id = ScheduleIntentId(Uuid::from_u128(1));
        let intent = ScheduleIntent::new(
            intent_id.clone(),
            "workspace-1",
            Some(goal_id.clone()),
            "",
            "daily status report",
            ScheduleIntentRecurrence::Daily { hour: 9, minute: 0 },
            "UTC",
            now + Duration::hours(1),
            ScheduleIntentTargetAction::DraftReport,
            None,
            vec![],
            AutonomyLevel::DraftOnly,
            "daily at 09:00 UTC status report",
            "ALLOW",
            now,
        );
        let mut trigger = WatchTrigger::recurring_time_due(
            Uuid::from_u128(3),
            goal_id,
            zen_agent_domain::FollowUpTaskId(Uuid::from_u128(4)),
            intent_id,
            ScheduleIntentRecurrence::Daily { hour: 9, minute: 0 },
            "UTC",
            now + Duration::hours(1),
            now,
        );
        trigger.mark_gate_delayed(
            SchedulerGatePolicy::Paused,
            SchedulerGateReason::UserDisabled,
            "operator paused schedule",
            now,
        );

        let preview = build_schedule_run_preview(
            &intent,
            Some(&trigger),
            now,
            ScheduleMissedRunPolicy::RequireOperatorReview,
            ScheduleRetryPolicy::NoRetry,
        )?;

        assert_eq!(preview.scheduler_gate_policy, SchedulerGatePolicy::Paused);
        assert_eq!(
            preview.scheduler_gate_reason,
            Some(SchedulerGateReason::UserDisabled)
        );
        assert_eq!(preview.blocked_reason, "operator paused schedule");
        assert_eq!(preview.side_effects, "none");
        assert_eq!(trigger.run_count, 0);
        assert!(trigger.last_fired_at.is_none());
        Ok(())
    }

    #[test]
    fn parser_and_runtime_share_timezone_calculation() -> Result<()> {
        let now = datetime!(2026-07-15 00:30 UTC);
        let parsed = parse_schedule_intent_text("daily at 09:00 Asia/Shanghai draft report", now);
        let runtime = RecurrenceCalculator.next_after(&parsed.recurrence, &parsed.timezone, now)?;
        assert_eq!(parsed.next_due_at, runtime.scheduled_at);
        Ok(())
    }

    #[test]
    fn parser_rejects_explicit_invalid_timezone_and_sixth_cron_field() {
        let now = datetime!(2026-07-15 00:00 UTC);
        let invalid_timezone =
            parse_schedule_intent_text("daily at 09:00 Mars/Olympus draft report", now);
        assert_eq!(invalid_timezone.state, "CLARIFICATION_NEEDED");
        assert!(invalid_timezone.review_note.contains("unsupported"));

        let sixth_field = parse_schedule_intent_text("cron 0 0 9 * * MON", now);
        assert_eq!(sixth_field.state, "CLARIFICATION_NEEDED");
        assert!(sixth_field.review_note.contains("five fields"));
    }
}
