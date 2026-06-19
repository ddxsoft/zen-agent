use anyhow::{anyhow, Result};
use async_trait::async_trait;
use time::{Date, Duration, Month, OffsetDateTime, Time};
use uuid::Uuid;
use zen_agent_domain::{
    AutonomyLevel, FollowUpTask, ScheduleIntent, ScheduleIntentId, ScheduleIntentRecurrence,
    ScheduleMissedRunPolicy, ScheduleRetryPolicy, ScheduleRunPreview, ScheduleRunReasonCode,
    ScheduledAutomationRun, ScheduledAutomationRunKind, ScheduledAutomationRunState,
    SchedulerGatePolicy, StewardshipGoal, WatchTrigger, WatchTriggerState,
};
use zen_agent_ports::StewardshipStorePort;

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
    pub runs: Vec<ScheduledAutomationRun>,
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

#[async_trait]
pub(crate) trait ScheduledAutomationHandoff:
    DraftFollowUpResumeHandoff + Send + Sync
{
    async fn create_scheduled_automation_approval_request(
        &self,
        goal: &StewardshipGoal,
        follow_up: &FollowUpTask,
        trigger: &WatchTrigger,
        schedule_intent: Option<&ScheduleIntent>,
        dedupe_key: &str,
        now: OffsetDateTime,
    ) -> Result<String>;

    async fn execute_scoped_scheduled_channel_send(
        &self,
        goal: &StewardshipGoal,
        follow_up: &FollowUpTask,
        trigger: &WatchTrigger,
        schedule_intent: &ScheduleIntent,
        dedupe_key: &str,
        now: OffsetDateTime,
    ) -> Result<ScheduledAutomationRun>;

    async fn execute_scoped_scheduled_tool_execution(
        &self,
        goal: &StewardshipGoal,
        follow_up: &FollowUpTask,
        trigger: &WatchTrigger,
        schedule_intent: &ScheduleIntent,
        dedupe_key: &str,
        now: OffsetDateTime,
    ) -> Result<ScheduledAutomationRun>;
}

pub use crate::stewardship::snapshot::ParsedScheduleIntent;

pub fn parse_schedule_intent_text_for_test(
    source_text: &str,
    now: OffsetDateTime,
) -> Result<ParsedScheduleIntent> {
    Ok(parse_schedule_intent_text(source_text, now))
}

pub fn compute_next_due_after_for_test(
    recurrence: &ScheduleIntentRecurrence,
    after: OffsetDateTime,
) -> Result<OffsetDateTime> {
    compute_next_due_after(recurrence, after)
}

pub fn build_schedule_run_preview_for_test(
    intent: &ScheduleIntent,
    trigger: Option<&WatchTrigger>,
    now: OffsetDateTime,
    missed_run_policy: ScheduleMissedRunPolicy,
    retry_policy: ScheduleRetryPolicy,
) -> Result<ScheduleRunPreview> {
    build_schedule_run_preview(intent, trigger, now, missed_run_policy, retry_policy)
}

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
    let candidates = store
        .list_scheduled_automation_candidates(&request.workspace_id, request.limit)
        .await?;
    let inspected_count = candidates.len();
    let mut persisted_runs = Vec::new();
    let mut deduped_count = 0;
    let mut missed_count = 0;

    for trigger in candidates {
        let dedupe_key = scheduled_automation_dedupe_key(&trigger);
        if store
            .get_scheduled_automation_run_by_dedupe_key(&dedupe_key)
            .await?
            .is_some()
        {
            deduped_count += 1;
            continue;
        }
        let Some(follow_up) = store.get_follow_up(&trigger.follow_up_task_id).await? else {
            continue;
        };
        let Some(goal) = store.get_goal(&trigger.goal_id).await? else {
            continue;
        };
        let schedule_intent = match trigger.origin_schedule_intent_id.as_ref() {
            Some(intent_id) => store.get_schedule_intent(intent_id).await?,
            None => None,
        };
        let missed_run_policy = schedule_intent
            .as_ref()
            .map(|intent| intent.missed_run_policy)
            .unwrap_or(ScheduleMissedRunPolicy::RunLatestOnly);
        let missed_run_reason = trigger
            .degraded_reason
            .starts_with("schedule.run.missed")
            .then(|| trigger.degraded_reason.clone());
        if missed_run_reason.is_some() {
            missed_count += 1;
        }

        let run = if matches!(
            trigger.scheduler_gate_policy,
            SchedulerGatePolicy::Paused | SchedulerGatePolicy::Throttled
        ) {
            build_scheduled_automation_run(
                &goal,
                &follow_up,
                &trigger,
                schedule_intent.as_ref(),
                ScheduledAutomationRunKind::ObserveOnly,
                ScheduledAutomationRunState::Blocked,
                &dedupe_key,
                "BLOCKED",
                None,
                None,
                None,
                None,
                None,
                format!(
                    "scheduler gate {} blocked scheduled automation",
                    trigger.scheduler_gate_policy.as_str()
                ),
                String::new(),
                request.now,
            )
        } else if matches!(
            missed_run_policy,
            ScheduleMissedRunPolicy::SkipMissed | ScheduleMissedRunPolicy::RequireOperatorReview
        ) && missed_run_reason.is_some()
        {
            let reason = missed_run_reason.unwrap_or_default();
            build_scheduled_automation_run(
                &goal,
                &follow_up,
                &trigger,
                schedule_intent.as_ref(),
                ScheduledAutomationRunKind::ObserveOnly,
                ScheduledAutomationRunState::Degraded,
                &dedupe_key,
                "BLOCKED",
                None,
                None,
                None,
                None,
                None,
                String::new(),
                if missed_run_policy == ScheduleMissedRunPolicy::RequireOperatorReview {
                    format!("{reason}; schedule.run.degraded operator review required")
                } else {
                    reason
                },
                request.now,
            )
        } else {
            match schedule_intent
                .as_ref()
                .map(|intent| &intent.required_autonomy_level)
            {
                Some(AutonomyLevel::ObserveOnly) | None => build_scheduled_automation_run(
                    &goal,
                    &follow_up,
                    &trigger,
                    schedule_intent.as_ref(),
                    ScheduledAutomationRunKind::ObserveOnly,
                    ScheduledAutomationRunState::Observed,
                    &dedupe_key,
                    "OBSERVE_ONLY",
                    None,
                    None,
                    None,
                    None,
                    None,
                    String::new(),
                    String::new(),
                    request.now,
                ),
                Some(AutonomyLevel::DraftOnly) => {
                    let draft = handoff
                        .execute_draft_resume(
                            follow_up.clone(),
                            goal.clone(),
                            DraftFollowUpResumeRequest {
                                follow_up_task_id: follow_up.follow_up_task_id.0.to_string(),
                                operator_reason: format!(
                                    "scheduled automation trigger {} run {}",
                                    trigger.watch_trigger_id.0, trigger.run_count
                                ),
                            },
                        )
                        .await?;
                    if draft.status == "DRAFT_CREATED" {
                        build_scheduled_automation_run(
                            &goal,
                            &follow_up,
                            &trigger,
                            schedule_intent.as_ref(),
                            ScheduledAutomationRunKind::DraftOnly,
                            ScheduledAutomationRunState::DraftCreated,
                            &dedupe_key,
                            &draft.autonomy_decision_kind,
                            None,
                            None,
                            None,
                            Some(draft.draft_task_id),
                            None,
                            String::new(),
                            String::new(),
                            request.now,
                        )
                    } else {
                        build_scheduled_automation_run(
                            &goal,
                            &follow_up,
                            &trigger,
                            schedule_intent.as_ref(),
                            ScheduledAutomationRunKind::DraftOnly,
                            ScheduledAutomationRunState::Blocked,
                            &dedupe_key,
                            &draft.autonomy_decision_kind,
                            None,
                            None,
                            None,
                            None,
                            None,
                            draft.blocked_reason,
                            String::new(),
                            request.now,
                        )
                    }
                }
                Some(AutonomyLevel::AskBeforeAction) => {
                    let approval_request_id = handoff
                        .create_scheduled_automation_approval_request(
                            &goal,
                            &follow_up,
                            &trigger,
                            schedule_intent.as_ref(),
                            &dedupe_key,
                            request.now,
                        )
                        .await?;
                    build_scheduled_automation_run(
                        &goal,
                        &follow_up,
                        &trigger,
                        schedule_intent.as_ref(),
                        ScheduledAutomationRunKind::ApprovalRequired,
                        ScheduledAutomationRunState::ApprovalPending,
                        &dedupe_key,
                        "REQUIRES_APPROVAL",
                        Some(approval_request_id),
                        None,
                        None,
                        None,
                        None,
                        String::new(),
                        String::new(),
                        request.now,
                    )
                }
                Some(AutonomyLevel::ScopedAutoAction) => {
                    if schedule_intent
                        .as_ref()
                        .and_then(|intent| intent.target_channel_id.as_ref())
                        .is_some()
                    {
                        handoff
                            .execute_scoped_scheduled_channel_send(
                                &goal,
                                &follow_up,
                                &trigger,
                                schedule_intent.as_ref().expect("schedule intent"),
                                &dedupe_key,
                                request.now,
                            )
                            .await?
                    } else if schedule_intent
                        .as_ref()
                        .is_some_and(|intent| !intent.allowed_tools.is_empty())
                    {
                        handoff
                            .execute_scoped_scheduled_tool_execution(
                                &goal,
                                &follow_up,
                                &trigger,
                                schedule_intent.as_ref().expect("schedule intent"),
                                &dedupe_key,
                                request.now,
                            )
                            .await?
                    } else {
                        build_scheduled_automation_run(
                            &goal,
                            &follow_up,
                            &trigger,
                            schedule_intent.as_ref(),
                            ScheduledAutomationRunKind::ScopedToolExecution,
                            ScheduledAutomationRunState::Blocked,
                            &dedupe_key,
                            "BLOCKED",
                            None,
                            None,
                            None,
                            None,
                            None,
                            "scoped scheduled automation requires target channel or allowed tool"
                                .to_owned(),
                            String::new(),
                            request.now,
                        )
                    }
                }
            }
        };

        persisted_runs.push(run);
    }

    Ok(ScheduledAutomationExecution {
        inspected_count,
        deduped_count,
        missed_count,
        runs: persisted_runs,
    })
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
    let next_due_at = trigger
        .and_then(|trigger| trigger.next_due_at.or(trigger.due_at))
        .unwrap_or(intent.next_due_at);
    let next_due_at = if next_due_at > now {
        next_due_at
    } else {
        compute_next_due_after(&intent.recurrence, now)?
    };

    let mut upcoming_due_at = Vec::new();
    let mut cursor = now;
    for _ in 0..3 {
        let due = compute_next_due_after(&intent.recurrence, cursor)?;
        upcoming_due_at.push(due);
        cursor = due;
    }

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
    let missed_run_outcome = if trigger
        .and_then(|trigger| trigger.last_fired_at)
        .is_some_and(|last_fired_at| last_fired_at < now && next_due_at < now)
    {
        match missed_run_policy {
            ScheduleMissedRunPolicy::SkipMissed => "missed runs will be skipped",
            ScheduleMissedRunPolicy::RunLatestOnly => "latest missed run only",
            ScheduleMissedRunPolicy::RequireOperatorReview => "missed run requires operator review",
        }
    } else {
        "no missed run"
    }
    .to_owned();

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

pub(crate) fn compute_next_due_after(
    recurrence: &ScheduleIntentRecurrence,
    after: OffsetDateTime,
) -> Result<OffsetDateTime> {
    match recurrence {
        ScheduleIntentRecurrence::Daily { hour, minute } => {
            Ok(next_daily_due(after, *hour, *minute))
        }
        ScheduleIntentRecurrence::Weekly {
            weekday,
            hour,
            minute,
        } => Ok(next_weekly_due(after, *weekday, *hour, *minute)),
        ScheduleIntentRecurrence::Monthly {
            day_of_month,
            hour,
            minute,
        } => next_monthly_due_after(after, *day_of_month, *hour, *minute),
        ScheduleIntentRecurrence::Cron { expression } => {
            compute_simple_cron_next_due(expression, after)
        }
    }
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
    ensure_supported_timezone(timezone)?;
    let recurrence = ScheduleIntentRecurrence::Daily { hour, minute };
    Ok(parsed_result(
        recurrence,
        timezone,
        now,
        next_daily_due(now, hour, minute),
    ))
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
    ensure_supported_timezone(timezone)?;
    let recurrence = ScheduleIntentRecurrence::Weekly {
        weekday,
        hour,
        minute,
    };
    Ok(parsed_result(
        recurrence,
        timezone,
        now,
        next_weekly_due(now, weekday, hour, minute),
    ))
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
    ensure_supported_timezone(timezone)?;
    let recurrence = ScheduleIntentRecurrence::Monthly {
        day_of_month,
        hour,
        minute,
    };
    Ok(parsed_result(
        recurrence,
        timezone,
        now,
        next_monthly_due(now, day_of_month, hour, minute),
    ))
}

fn parse_cron(tokens: &[&str], now: OffsetDateTime) -> Result<ParsedScheduleIntent, String> {
    if tokens.len() < 6 {
        return Err("ambiguous schedule: cron recurrence requires five fields".to_owned());
    }
    let expression = tokens[1..6].join(" ");
    let timezone = parse_timezone_token(tokens.get(6).copied()).unwrap_or("UTC");
    ensure_supported_timezone(timezone)?;
    let recurrence = ScheduleIntentRecurrence::Cron { expression };
    Ok(parsed_result(
        recurrence,
        timezone,
        now,
        next_cron_due(tokens, now),
    ))
}

fn parsed_result(
    recurrence: ScheduleIntentRecurrence,
    timezone: &str,
    now: OffsetDateTime,
    next_due_at: OffsetDateTime,
) -> ParsedScheduleIntent {
    ParsedScheduleIntent {
        recurrence_kind: recurrence.kind().to_owned(),
        recurrence_summary: recurrence.summary(),
        recurrence,
        timezone: timezone.to_owned(),
        next_due_at: if next_due_at > now {
            next_due_at
        } else {
            now + Duration::days(1)
        },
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
    let value = value?;
    if is_supported_timezone(value) {
        Some(value)
    } else {
        None
    }
}

fn ensure_supported_timezone(value: &str) -> Result<(), String> {
    if is_supported_timezone(value) {
        Ok(())
    } else {
        Err(format!("ambiguous schedule: unsupported timezone {value}"))
    }
}

fn is_supported_timezone(value: &str) -> bool {
    if value == "UTC" || value == "Asia/Shanghai" {
        return true;
    }
    let bytes = value.as_bytes();
    if bytes.len() != 6 || !(bytes[0] == b'+' || bytes[0] == b'-') || bytes[3] != b':' {
        return false;
    }
    let hour = value[1..3].parse::<u8>();
    let minute = value[4..6].parse::<u8>();
    matches!((hour, minute), (Ok(hour), Ok(minute)) if hour <= 23 && minute <= 59)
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

fn next_daily_due(now: OffsetDateTime, hour: u8, minute: u8) -> OffsetDateTime {
    let candidate = now
        .replace_hour(hour)
        .and_then(|value| value.replace_minute(minute))
        .and_then(|value| value.replace_second(0))
        .and_then(|value| value.replace_nanosecond(0))
        .unwrap_or(now + Duration::days(1));
    if candidate > now {
        candidate
    } else {
        candidate + Duration::days(1)
    }
}

fn next_weekly_due(now: OffsetDateTime, weekday: u8, hour: u8, minute: u8) -> OffsetDateTime {
    let current = now.weekday().number_from_monday();
    let time = match Time::from_hms(hour, minute, 0) {
        Ok(time) => time,
        Err(_) => return now + Duration::days(7),
    };
    for offset in 0..=7 {
        let candidate_day = now + Duration::days(offset);
        if candidate_day.weekday().number_from_monday() == weekday {
            let candidate = candidate_day
                .date()
                .with_time(time)
                .assume_offset(now.offset());
            if candidate > now {
                return candidate;
            }
        }
    }
    let days = i64::from((weekday + 7 - current) % 7).max(1);
    now + Duration::days(days)
}

fn next_monthly_due(
    now: OffsetDateTime,
    _day_of_month: u8,
    hour: u8,
    minute: u8,
) -> OffsetDateTime {
    next_daily_due(now + Duration::days(30), hour, minute)
}

fn next_monthly_due_after(
    after: OffsetDateTime,
    day_of_month: u8,
    hour: u8,
    minute: u8,
) -> Result<OffsetDateTime> {
    let time = Time::from_hms(hour, minute, 0)?;
    let mut year = after.year();
    let mut month = after.month();
    for _ in 0..24 {
        if let Some(candidate) = calendar_candidate(year, month, day_of_month, time, after) {
            if candidate > after {
                return Ok(candidate);
            }
        }
        (year, month) = next_month(year, month);
    }
    Err(anyhow!("unsupported monthly recurrence"))
}

fn calendar_candidate(
    year: i32,
    month: Month,
    day_of_month: u8,
    time: Time,
    after: OffsetDateTime,
) -> Option<OffsetDateTime> {
    let date = Date::from_calendar_date(year, month, day_of_month).ok()?;
    Some(date.with_time(time).assume_offset(after.offset()))
}

fn next_month(year: i32, month: Month) -> (i32, Month) {
    match month.next() {
        Month::January => (year + 1, Month::January),
        next => (year, next),
    }
}

fn next_cron_due(tokens: &[&str], now: OffsetDateTime) -> OffsetDateTime {
    let minute = tokens.get(1).and_then(|value| value.parse::<u8>().ok());
    let hour = tokens.get(2).and_then(|value| value.parse::<u8>().ok());
    match (hour, minute) {
        (Some(hour), Some(minute)) if hour <= 23 && minute <= 59 => {
            next_daily_due(now, hour, minute)
        }
        _ => now + Duration::days(1),
    }
}

fn compute_simple_cron_next_due(expression: &str, after: OffsetDateTime) -> Result<OffsetDateTime> {
    let fields = expression.split_whitespace().collect::<Vec<_>>();
    if fields.len() != 5 {
        return Err(anyhow!("unsupported cron recurrence: expected five fields"));
    }
    let minute = fields[0]
        .parse::<u8>()
        .map_err(|_| anyhow!("unsupported cron recurrence: minute must be numeric"))?;
    let hour = fields[1]
        .parse::<u8>()
        .map_err(|_| anyhow!("unsupported cron recurrence: hour must be numeric"))?;
    if hour > 23 || minute > 59 {
        return Err(anyhow!("unsupported cron recurrence: time out of range"));
    }
    if fields[2] != "*" || fields[3] != "*" {
        return Err(anyhow!(
            "unsupported cron recurrence: day and month fields must be wildcard"
        ));
    }
    if fields[4] == "*" {
        return Ok(next_daily_due(after, hour, minute));
    }
    let weekday = fields[4]
        .parse::<u8>()
        .map_err(|_| anyhow!("unsupported cron recurrence: weekday must be numeric"))?;
    if !(1..=7).contains(&weekday) {
        return Err(anyhow!(
            "unsupported cron recurrence: weekday must be 1..=7"
        ));
    }
    Ok(next_weekly_due(after, weekday, hour, minute))
}

fn infer_action_summary(source_text: &str) -> String {
    let trimmed = source_text.trim();
    if trimmed.is_empty() {
        "scheduled action".to_owned()
    } else {
        trimmed.to_owned()
    }
}
