use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_domain::{
    AutonomyLevel, FollowUpTask, FollowUpTaskId, FollowUpTaskState, GoalMemoryLink,
    GoalMemoryLinkKind, ScheduleIntent, ScheduleIntentId, ScheduleIntentRecurrence,
    ScheduleIntentReviewState, ScheduleIntentState, ScheduleIntentTargetAction,
    ScheduledAutomationRun, ScheduledAutomationRunId, ScheduledAutomationRunKind,
    ScheduledAutomationRunState, SchedulerGatePolicy, SchedulerGateReason, SessionId,
    StewardshipGoal, StewardshipGoalId, StewardshipGoalState, TaskId, WatchTrigger, WatchTriggerId,
    WatchTriggerKind, WatchTriggerState,
};

#[test]
fn stewardship_domain_validates_goal_followup_trigger_and_memory_link_contract() {
    let now = OffsetDateTime::now_utc();
    let goal = StewardshipGoal::new(
        StewardshipGoalId(Uuid::new_v4()),
        "default",
        "Track project reply",
        "Prepare a response when the customer replies.",
        "Draft only; ask before external send.",
        now,
    );
    assert_eq!(goal.state, StewardshipGoalState::Active);
    assert!(goal.validate().is_ok());

    let follow_up = FollowUpTask::new(
        FollowUpTaskId(Uuid::new_v4()),
        goal.goal_id.clone(),
        SessionId(Uuid::new_v4()),
        "Wait for customer reply and draft response",
        now,
    );
    assert_eq!(follow_up.state, FollowUpTaskState::Pending);
    assert!(follow_up.validate().is_ok());

    let trigger = WatchTrigger::time_due(
        Uuid::new_v4(),
        goal.goal_id.clone(),
        follow_up.follow_up_task_id.clone(),
        now + Duration::minutes(30),
        now,
    );
    assert_eq!(trigger.kind, WatchTriggerKind::Time);
    assert_eq!(trigger.state, WatchTriggerState::Active);
    assert!(trigger.validate().is_ok());

    let link = GoalMemoryLink::new(
        Uuid::new_v4(),
        goal.goal_id.clone(),
        GoalMemoryLinkKind::Task,
        TaskId(Uuid::new_v4()),
        "initial task outcome",
        "TASK:initial",
        100,
        now,
    );
    assert!(link.validate().is_ok());
}

#[test]
fn goal_memory_link_supports_m4_source_kinds_and_dedupe_key() {
    use zen_agent_domain::{GoalMemoryLink, GoalMemoryLinkKind, StewardshipGoalId};

    assert_eq!(GoalMemoryLinkKind::FollowUpTask.as_str(), "FOLLOW_UP_TASK");
    assert_eq!(
        GoalMemoryLinkKind::ChannelEvidence.as_str(),
        "CHANNEL_EVIDENCE"
    );

    let source_id = Uuid::new_v4();
    let link = GoalMemoryLink::new(
        Uuid::new_v4(),
        StewardshipGoalId(Uuid::new_v4()),
        GoalMemoryLinkKind::ChannelEvidence,
        source_id,
        "channel evidence from email.default".to_owned(),
        "CHANNEL_EVIDENCE:email.default:message-1".to_owned(),
        80,
        time::OffsetDateTime::now_utc(),
    );

    assert_eq!(link.dedupe_key, "CHANNEL_EVIDENCE:email.default:message-1");
    assert_eq!(link.confidence, 80);
    link.validate().unwrap();
}

#[test]
fn scheduled_automation_run_kinds_states_and_link_kind_have_stable_names() {
    assert_eq!(
        ScheduledAutomationRunKind::ObserveOnly.as_str(),
        "OBSERVE_ONLY"
    );
    assert_eq!(ScheduledAutomationRunKind::DraftOnly.as_str(), "DRAFT_ONLY");
    assert_eq!(
        ScheduledAutomationRunKind::ApprovalRequired.as_str(),
        "APPROVAL_REQUIRED"
    );
    assert_eq!(
        ScheduledAutomationRunKind::ScopedChannelSend.as_str(),
        "SCOPED_CHANNEL_SEND"
    );
    assert_eq!(
        ScheduledAutomationRunKind::ScopedToolExecution.as_str(),
        "SCOPED_TOOL_EXECUTION"
    );

    assert_eq!(ScheduledAutomationRunState::Pending.as_str(), "PENDING");
    assert_eq!(ScheduledAutomationRunState::Observed.as_str(), "OBSERVED");
    assert_eq!(
        ScheduledAutomationRunState::DraftCreated.as_str(),
        "DRAFT_CREATED"
    );
    assert_eq!(
        ScheduledAutomationRunState::ApprovalPending.as_str(),
        "APPROVAL_PENDING"
    );
    assert_eq!(
        ScheduledAutomationRunState::DeliveryQueued.as_str(),
        "DELIVERY_QUEUED"
    );
    assert_eq!(
        ScheduledAutomationRunState::ToolExecuted.as_str(),
        "TOOL_EXECUTED"
    );
    assert_eq!(ScheduledAutomationRunState::Blocked.as_str(), "BLOCKED");
    assert_eq!(ScheduledAutomationRunState::Degraded.as_str(), "DEGRADED");
    assert_eq!(
        GoalMemoryLinkKind::ScheduledAutomationRun.as_str(),
        "SCHEDULED_AUTOMATION_RUN"
    );
}

#[test]
fn scheduled_automation_run_validates_required_evidence() {
    let now = OffsetDateTime::now_utc();
    let mut run = ScheduledAutomationRun {
        scheduled_automation_run_id: ScheduledAutomationRunId(Uuid::new_v4()),
        workspace_id: "default".to_owned(),
        goal_id: StewardshipGoalId(Uuid::new_v4()),
        follow_up_task_id: FollowUpTaskId(Uuid::new_v4()),
        watch_trigger_id: WatchTriggerId(Uuid::new_v4()),
        origin_schedule_intent_id: Some(ScheduleIntentId(Uuid::new_v4())),
        trigger_run_count: 1,
        kind: ScheduledAutomationRunKind::ObserveOnly,
        state: ScheduledAutomationRunState::Observed,
        dedupe_key: "WATCH_TRIGGER:trigger-1:RUN:1".to_owned(),
        action_summary: "observe recurring trigger".to_owned(),
        autonomy_level: "OBSERVE_ONLY".to_owned(),
        autonomy_decision_kind: "OBSERVE_ONLY".to_owned(),
        scheduler_gate_policy: "NORMAL".to_owned(),
        scheduler_gate_reason: "UNKNOWN".to_owned(),
        prompt_guard_verdict: "ALLOW".to_owned(),
        approval_request_id: None,
        delivery_attempt_id: None,
        tool_call_id: None,
        draft_task_id: None,
        audit_event_id: None,
        blocked_reason: String::new(),
        degraded_reason: String::new(),
        created_at: now,
        updated_at: now,
    };

    assert!(run.validate().is_ok());

    run.trigger_run_count = 0;
    assert!(run.validate().is_err());
    run.trigger_run_count = 1;

    run.dedupe_key.clear();
    assert!(run.validate().is_err());
    run.dedupe_key = "WATCH_TRIGGER:trigger-1:RUN:1".to_owned();

    run.state = ScheduledAutomationRunState::Blocked;
    assert!(run.validate().is_err());
    run.blocked_reason = "scheduler gate paused".to_owned();
    assert!(run.validate().is_ok());

    run.state = ScheduledAutomationRunState::Degraded;
    run.blocked_reason.clear();
    assert!(run.validate().is_err());
    run.degraded_reason = "delivery binding missing".to_owned();
    assert!(run.validate().is_ok());

    run.state = ScheduledAutomationRunState::DeliveryQueued;
    run.degraded_reason.clear();
    assert!(run.validate().is_err());
    run.delivery_attempt_id = Some("delivery-1".to_owned());
    assert!(run.validate().is_ok());

    run.state = ScheduledAutomationRunState::ToolExecuted;
    assert!(run.validate().is_err());
    run.tool_call_id = Some("tool-1".to_owned());
    assert!(run.validate().is_ok());

    run.state = ScheduledAutomationRunState::DraftCreated;
    assert!(run.validate().is_err());
    run.draft_task_id = Some("draft-1".to_owned());
    assert!(run.validate().is_ok());

    run.state = ScheduledAutomationRunState::ApprovalPending;
    assert!(run.validate().is_err());
    run.approval_request_id = Some("approval-1".to_owned());
    assert!(run.validate().is_ok());
}

#[test]
fn goal_memory_link_can_reference_memory_evidence_chunk_id() {
    assert_eq!(
        GoalMemoryLinkKind::MemoryEvidenceChunk.as_str(),
        "MEMORY_EVIDENCE_CHUNK"
    );

    let link = GoalMemoryLink::new(
        Uuid::new_v4(),
        StewardshipGoalId(Uuid::new_v4()),
        GoalMemoryLinkKind::MemoryEvidenceChunk,
        "mev:abc123".to_owned(),
        "memory evidence chunk mev:abc123".to_owned(),
        "MEMORY_EVIDENCE_CHUNK:mev:abc123".to_owned(),
        80,
        OffsetDateTime::now_utc(),
    );

    assert_eq!(link.source_id, "mev:abc123");
    link.validate().unwrap();
}

#[test]
fn non_time_watch_triggers_validate_required_signal_evidence() {
    let now = OffsetDateTime::now_utc();
    let goal_id = StewardshipGoalId(Uuid::new_v4());
    let follow_up_task_id = FollowUpTaskId(Uuid::new_v4());

    let mut channel_trigger = WatchTrigger {
        watch_trigger_id: zen_agent_domain::WatchTriggerId(Uuid::new_v4()),
        goal_id: goal_id.clone(),
        follow_up_task_id: follow_up_task_id.clone(),
        kind: WatchTriggerKind::ChannelMessage,
        state: WatchTriggerState::Active,
        due_at: None,
        origin_schedule_intent_id: None,
        recurrence: None,
        timezone: String::new(),
        next_due_at: None,
        last_fired_at: None,
        run_count: 0,
        failure_count: 0,
        scheduler_gate_policy: SchedulerGatePolicy::Normal,
        scheduler_gate_reason: None,
        pause_reason: String::new(),
        degraded_reason: String::new(),
        channel_adapter_id: "email.default".to_owned(),
        external_thread_id: "subject:renewal".to_owned(),
        task_id: None,
        fire_reason: String::new(),
        cancel_reason: String::new(),
        created_at: now,
        updated_at: now,
    };
    assert!(channel_trigger.validate().is_ok());
    channel_trigger.external_thread_id.clear();
    assert!(channel_trigger.validate().is_err());

    let task_trigger = WatchTrigger {
        watch_trigger_id: zen_agent_domain::WatchTriggerId(Uuid::new_v4()),
        goal_id,
        follow_up_task_id,
        kind: WatchTriggerKind::TaskOutcome,
        state: WatchTriggerState::Active,
        due_at: None,
        origin_schedule_intent_id: None,
        recurrence: None,
        timezone: String::new(),
        next_due_at: None,
        last_fired_at: None,
        run_count: 0,
        failure_count: 0,
        scheduler_gate_policy: SchedulerGatePolicy::Normal,
        scheduler_gate_reason: None,
        pause_reason: String::new(),
        degraded_reason: String::new(),
        channel_adapter_id: String::new(),
        external_thread_id: String::new(),
        task_id: Some(TaskId(Uuid::new_v4())),
        fire_reason: String::new(),
        cancel_reason: String::new(),
        created_at: now,
        updated_at: now,
    };
    assert!(task_trigger.validate().is_ok());
}

#[test]
fn draft_follow_up_resume_payloads_round_trip_evidence() {
    use zen_agent_domain::{
        DraftFollowUpResumeBlockedPayload, DraftFollowUpResumeCreatedPayload, RuntimeEventKind,
    };

    assert_eq!(
        RuntimeEventKind::DraftFollowUpResumeCreated.as_str(),
        "DraftFollowUpResumeCreated"
    );
    assert_eq!(
        RuntimeEventKind::DraftFollowUpResumeBlocked.as_str(),
        "DraftFollowUpResumeBlocked"
    );

    let created = DraftFollowUpResumeCreatedPayload {
        follow_up_task_id: "follow-1".to_owned(),
        goal_id: "goal-1".to_owned(),
        source_session_id: "session-1".to_owned(),
        draft_task_id: "task-1".to_owned(),
        trigger_kind: "CHANNEL_MESSAGE".to_owned(),
        trigger_evidence: "mail-1".to_owned(),
        autonomy_decision_kind: "DRAFT_ONLY".to_owned(),
        delegation_scope_id: None,
        channel_adapter_id: Some("email.default".to_owned()),
        external_thread_id: Some("subject:v0.5.2-pilot".to_owned()),
        source_channel_message_id: Some("mail-1".to_owned()),
    };
    let json = serde_json::to_string(&created).unwrap();
    let decoded: DraftFollowUpResumeCreatedPayload = serde_json::from_str(&json).unwrap();
    assert_eq!(decoded.draft_task_id, "task-1");
    assert_eq!(decoded.channel_adapter_id.as_deref(), Some("email.default"));

    let blocked = DraftFollowUpResumeBlockedPayload {
        follow_up_task_id: "follow-1".to_owned(),
        goal_id: "goal-1".to_owned(),
        source_session_id: "session-1".to_owned(),
        autonomy_decision_kind: "BLOCKED".to_owned(),
        blocked_reason: "workspace autonomy is OBSERVE_ONLY".to_owned(),
        trigger_evidence: "manual".to_owned(),
    };
    assert!(serde_json::to_string(&blocked)
        .unwrap()
        .contains("OBSERVE_ONLY"));
}

#[test]
fn schedule_intent_validates_recurrence_timezone_and_target_action() {
    let now = time::macros::datetime!(2026-05-17 09:00 UTC);
    let intent = ScheduleIntent::new(
        ScheduleIntentId(Uuid::from_u128(1)),
        "default",
        Some(StewardshipGoalId(Uuid::from_u128(2))),
        "",
        "daily report",
        ScheduleIntentRecurrence::Daily { hour: 9, minute: 0 },
        "Asia/Shanghai",
        now + Duration::days(1),
        ScheduleIntentTargetAction::DraftReport,
        Some("email.default".to_owned()),
        vec!["native.fs.read".to_owned()],
        AutonomyLevel::DraftOnly,
        "daily at 09:00 Asia/Shanghai draft report",
        "ALLOW",
        now,
    );

    assert!(intent.validate().is_ok());
    assert_eq!(intent.state.as_str(), "PENDING_REVIEW");
    assert_eq!(intent.recurrence.summary(), "DAILY 09:00");
    assert_eq!(intent.review_state.as_str(), "PENDING_REVIEW");
    assert_eq!(intent.target_action.as_str(), "DRAFT_REPORT");
    assert_eq!(intent.required_autonomy_level.as_str(), "DRAFT_ONLY");
}

#[test]
fn schedule_intent_rejects_missing_goal_and_goal_proposal_together() {
    let now = time::macros::datetime!(2026-05-17 09:00 UTC);
    let mut intent = ScheduleIntent::new(
        ScheduleIntentId(Uuid::from_u128(3)),
        "default",
        None,
        "",
        "weekly audit",
        ScheduleIntentRecurrence::Weekly {
            weekday: 5,
            hour: 17,
            minute: 0,
        },
        "UTC",
        now + Duration::days(5),
        ScheduleIntentTargetAction::DraftReport,
        None,
        vec![],
        AutonomyLevel::DraftOnly,
        "weekly friday at 17:00",
        "ALLOW",
        now,
    );

    assert!(intent.validate().is_err());
    intent.goal_proposal = "Create goal: weekly repository audit".to_owned();
    assert!(intent.validate().is_ok());
}

#[test]
fn schedule_intent_states_and_review_states_have_stable_names() {
    assert_eq!(
        ScheduleIntentState::PendingReview.as_str(),
        "PENDING_REVIEW"
    );
    assert_eq!(
        ScheduleIntentState::ClarificationNeeded.as_str(),
        "CLARIFICATION_NEEDED"
    );
    assert_eq!(ScheduleIntentState::Approved.as_str(), "APPROVED");
    assert_eq!(ScheduleIntentState::Canceled.as_str(), "CANCELED");
    assert_eq!(ScheduleIntentState::Blocked.as_str(), "BLOCKED");

    assert_eq!(
        ScheduleIntentReviewState::PendingReview.as_str(),
        "PENDING_REVIEW"
    );
    assert_eq!(ScheduleIntentReviewState::Approved.as_str(), "APPROVED");
    assert_eq!(ScheduleIntentReviewState::Rejected.as_str(), "REJECTED");
}

#[test]
fn schedule_intent_validates_cron_timezone_and_next_due_boundary() {
    let now = time::macros::datetime!(2026-05-17 09:00 UTC);
    let valid = ScheduleIntent::new(
        ScheduleIntentId(Uuid::from_u128(4)),
        "default",
        Some(StewardshipGoalId(Uuid::from_u128(5))),
        "",
        "weekly cron report",
        ScheduleIntentRecurrence::Cron {
            expression: "0 9 * * 1".to_owned(),
        },
        "+08:00",
        now + Duration::days(1),
        ScheduleIntentTargetAction::ObserveOnly,
        None,
        vec![],
        AutonomyLevel::ObserveOnly,
        "cron 0 9 * * 1 +08:00",
        "ALLOW",
        now,
    );
    assert!(valid.validate().is_ok());
    assert_eq!(valid.recurrence.summary(), "CRON 0 9 * * 1");

    let mut invalid_cron = valid.clone();
    invalid_cron.recurrence = ScheduleIntentRecurrence::Cron {
        expression: "0 9 * * 1 extra".to_owned(),
    };
    assert!(invalid_cron.validate().is_err());

    let mut invalid_timezone = valid.clone();
    invalid_timezone.timezone = "Mars/Base".to_owned();
    assert!(invalid_timezone.validate().is_err());

    let mut invalid_due = valid;
    invalid_due.next_due_at = now;
    assert!(invalid_due.validate().is_err());
}

#[test]
fn recurring_watch_trigger_validates_gate_policy_and_reschedule_state() {
    let now = time::macros::datetime!(2026-05-17 09:00 UTC);
    let next_due = now + Duration::days(1);
    let mut trigger = WatchTrigger::recurring_time_due(
        Uuid::from_u128(10),
        StewardshipGoalId(Uuid::from_u128(11)),
        FollowUpTaskId(Uuid::from_u128(12)),
        ScheduleIntentId(Uuid::from_u128(13)),
        ScheduleIntentRecurrence::Daily { hour: 9, minute: 0 },
        "UTC",
        next_due,
        now,
    );

    assert_eq!(SchedulerGatePolicy::Aggressive.as_str(), "AGGRESSIVE");
    assert_eq!(SchedulerGatePolicy::Normal.as_str(), "NORMAL");
    assert_eq!(SchedulerGatePolicy::Throttled.as_str(), "THROTTLED");
    assert_eq!(SchedulerGatePolicy::Paused.as_str(), "PAUSED");
    assert_eq!(SchedulerGateReason::UserDisabled.as_str(), "USER_DISABLED");
    assert_eq!(SchedulerGateReason::SignedOut.as_str(), "SIGNED_OUT");
    assert_eq!(SchedulerGateReason::HostPressure.as_str(), "HOST_PRESSURE");
    assert_eq!(SchedulerGateReason::Unknown.as_str(), "UNKNOWN");
    assert!(trigger.is_recurring());
    assert!(trigger.validate().is_ok());
    assert_eq!(trigger.run_count, 0);

    let second_due = next_due + Duration::days(1);
    trigger.mark_recurring_fired("recurring TIME trigger fired", second_due, next_due);
    assert_eq!(trigger.state, WatchTriggerState::Active);
    assert_eq!(trigger.run_count, 1);
    assert_eq!(trigger.last_fired_at, Some(next_due));
    assert_eq!(trigger.due_at, Some(second_due));
    assert_eq!(trigger.next_due_at, Some(second_due));
    assert!(trigger.validate().is_ok());
}

#[test]
fn recurring_watch_trigger_pause_throttle_and_cancel_keep_audit_fields() {
    let now = time::macros::datetime!(2026-05-17 09:00 UTC);
    let mut trigger = WatchTrigger::recurring_time_due(
        Uuid::from_u128(20),
        StewardshipGoalId(Uuid::from_u128(21)),
        FollowUpTaskId(Uuid::from_u128(22)),
        ScheduleIntentId(Uuid::from_u128(23)),
        ScheduleIntentRecurrence::Weekly {
            weekday: 5,
            hour: 17,
            minute: 30,
        },
        "UTC",
        now + Duration::days(5),
        now,
    );

    trigger.pause("operator disabled schedule", now);
    assert_eq!(trigger.scheduler_gate_policy, SchedulerGatePolicy::Paused);
    assert_eq!(
        trigger.scheduler_gate_reason,
        Some(SchedulerGateReason::UserDisabled)
    );
    assert!(trigger.validate().is_ok());

    trigger.mark_gate_delayed(
        SchedulerGatePolicy::Throttled,
        SchedulerGateReason::HostPressure,
        "host pressure delayed recurring trigger",
        now + Duration::minutes(1),
    );
    assert_eq!(
        trigger.scheduler_gate_policy,
        SchedulerGatePolicy::Throttled
    );
    assert_eq!(trigger.failure_count, 0);
    assert!(trigger.validate().is_ok());

    trigger.cancel(
        "operator canceled recurring trigger",
        now + Duration::minutes(2),
    );
    assert_eq!(trigger.state, WatchTriggerState::Canceled);
    assert_eq!(
        trigger.origin_schedule_intent_id,
        Some(ScheduleIntentId(Uuid::from_u128(23)))
    );
    assert!(!trigger.cancel_reason.is_empty());
    assert!(trigger.validate().is_ok());
}

#[test]
fn scheduler_productization_policy_and_reason_values_are_stable() {
    use zen_agent_domain::{
        ScheduleMissedRunPolicy, ScheduleRetryPolicy, ScheduleRunReasonCode,
    };

    assert_eq!(ScheduleMissedRunPolicy::SkipMissed.as_str(), "SKIP_MISSED");
    assert_eq!(
        ScheduleMissedRunPolicy::RunLatestOnly.as_str(),
        "RUN_LATEST_ONLY"
    );
    assert_eq!(
        ScheduleMissedRunPolicy::RequireOperatorReview.as_str(),
        "REQUIRE_OPERATOR_REVIEW"
    );
    assert_eq!(
        ScheduleMissedRunPolicy::parse("RUN_LATEST_ONLY").unwrap(),
        ScheduleMissedRunPolicy::RunLatestOnly
    );
    assert!(ScheduleMissedRunPolicy::parse("RUN_ALL_MISSED").is_err());

    assert_eq!(ScheduleRetryPolicy::NoRetry.as_str(), "NO_RETRY");
    assert_eq!(
        ScheduleRetryPolicy::RetryWithBackoff.as_str(),
        "RETRY_WITH_BACKOFF"
    );
    assert_eq!(
        ScheduleRetryPolicy::DegradeAfterLimit.as_str(),
        "DEGRADE_AFTER_LIMIT"
    );
    assert_eq!(
        ScheduleRetryPolicy::parse("DEGRADE_AFTER_LIMIT").unwrap(),
        ScheduleRetryPolicy::DegradeAfterLimit
    );
    assert!(ScheduleRetryPolicy::parse("FOREVER").is_err());

    assert_eq!(
        ScheduleRunReasonCode::AuthorizationRequired.as_str(),
        "schedule.authorization.required"
    );
    assert_eq!(
        ScheduleRunReasonCode::AuthorizationApproved.as_str(),
        "schedule.authorization.approved"
    );
    assert_eq!(
        ScheduleRunReasonCode::PreviewReady.as_str(),
        "schedule.preview.ready"
    );
    assert_eq!(ScheduleRunReasonCode::RunDue.as_str(), "schedule.run.due");
    assert_eq!(
        ScheduleRunReasonCode::RunDeduped.as_str(),
        "schedule.run.deduped"
    );
    assert_eq!(
        ScheduleRunReasonCode::RunMissed.as_str(),
        "schedule.run.missed"
    );
    assert_eq!(
        ScheduleRunReasonCode::RunGated.as_str(),
        "schedule.run.gated"
    );
    assert_eq!(
        ScheduleRunReasonCode::RetryScheduled.as_str(),
        "schedule.run.retry_scheduled"
    );
    assert_eq!(
        ScheduleRunReasonCode::RunDegraded.as_str(),
        "schedule.run.degraded"
    );
    assert_eq!(
        ScheduleRunReasonCode::RunCompleted.as_str(),
        "schedule.run.completed"
    );
    assert_eq!(
        ScheduleRunReasonCode::RunBlocked.as_str(),
        "schedule.run.blocked"
    );
}

#[test]
fn schedule_authorization_snapshot_validates_operator_review_boundary() -> anyhow::Result<()> {
    use time::OffsetDateTime;
    use uuid::Uuid;
    use zen_agent_domain::{
        ScheduleAuthorizationSnapshot, ScheduleIntentId, ScheduleIntentTargetAction,
        ScheduleMissedRunPolicy, ScheduleRetryPolicy, SchedulerGatePolicy,
        StewardshipGoalId, WatchTriggerId,
    };

    let approved_at = OffsetDateTime::UNIX_EPOCH;
    let snapshot = ScheduleAuthorizationSnapshot {
        schedule_intent_id: ScheduleIntentId(Uuid::from_u128(1)),
        watch_trigger_id: Some(WatchTriggerId(Uuid::from_u128(2))),
        workspace_id: "workspace-1".to_owned(),
        goal_id: Some(StewardshipGoalId(Uuid::from_u128(3))),
        action_summary: "daily status report".to_owned(),
        recurrence_summary: "DAILY 09:00".to_owned(),
        timezone: "UTC".to_owned(),
        target_action: ScheduleIntentTargetAction::DraftReport,
        target_channel_id: Some("channel.email.primary".to_owned()),
        allowed_tools: vec!["native.echo".to_owned()],
        required_autonomy_level: "DRAFT_ONLY".to_owned(),
        scheduler_gate_policy: SchedulerGatePolicy::Normal,
        missed_run_policy: ScheduleMissedRunPolicy::RunLatestOnly,
        retry_policy: ScheduleRetryPolicy::DegradeAfterLimit,
        operator_reason: "operator approved daily status report".to_owned(),
        approved_by: "local-operator".to_owned(),
        approved_at: Some(approved_at),
        redaction_marker: "names_only".to_owned(),
    };

    snapshot.validate()?;
    assert_eq!(snapshot.missed_run_policy.as_str(), "RUN_LATEST_ONLY");
    assert_eq!(snapshot.retry_policy.as_str(), "DEGRADE_AFTER_LIMIT");
    Ok(())
}

#[test]
fn schedule_authorization_snapshot_rejects_missing_review_evidence() {
    use time::OffsetDateTime;
    use uuid::Uuid;
    use zen_agent_domain::{
        ScheduleAuthorizationSnapshot, ScheduleIntentId, ScheduleIntentTargetAction,
        ScheduleMissedRunPolicy, ScheduleRetryPolicy, SchedulerGatePolicy,
    };

    let snapshot = ScheduleAuthorizationSnapshot {
        schedule_intent_id: ScheduleIntentId(Uuid::from_u128(1)),
        watch_trigger_id: None,
        workspace_id: String::new(),
        goal_id: None,
        action_summary: String::new(),
        recurrence_summary: String::new(),
        timezone: "UTC".to_owned(),
        target_action: ScheduleIntentTargetAction::DraftReport,
        target_channel_id: None,
        allowed_tools: vec!["".to_owned()],
        required_autonomy_level: String::new(),
        scheduler_gate_policy: SchedulerGatePolicy::Normal,
        missed_run_policy: ScheduleMissedRunPolicy::SkipMissed,
        retry_policy: ScheduleRetryPolicy::NoRetry,
        operator_reason: String::new(),
        approved_by: String::new(),
        approved_at: Some(OffsetDateTime::UNIX_EPOCH),
        redaction_marker: String::new(),
    };

    let err = snapshot.validate().unwrap_err();
    assert!(err.to_string().contains("workspace id is required"));
}

#[test]
fn schedule_run_preview_validates_side_effect_free_projection() -> anyhow::Result<()> {
    use time::OffsetDateTime;
    use uuid::Uuid;
    use zen_agent_domain::{
        ScheduleIntentId, ScheduleMissedRunPolicy, ScheduleRetryPolicy,
        ScheduleRunPreview, ScheduleRunReasonCode, SchedulerGatePolicy,
        StewardshipGoalId, WatchTriggerId,
    };

    let now = OffsetDateTime::UNIX_EPOCH;
    let preview = ScheduleRunPreview {
        schedule_intent_id: ScheduleIntentId(Uuid::from_u128(1)),
        watch_trigger_id: Some(WatchTriggerId(Uuid::from_u128(2))),
        workspace_id: "workspace-1".to_owned(),
        goal_id: Some(StewardshipGoalId(Uuid::from_u128(3))),
        action_summary: "daily status report".to_owned(),
        recurrence_summary: "DAILY 09:00".to_owned(),
        timezone: "UTC".to_owned(),
        next_due_at: now + time::Duration::hours(1),
        upcoming_due_at: vec![now + time::Duration::hours(1)],
        scheduler_gate_policy: SchedulerGatePolicy::Normal,
        scheduler_gate_reason: None,
        missed_run_policy: ScheduleMissedRunPolicy::RunLatestOnly,
        missed_run_outcome: "no missed run".to_owned(),
        retry_policy: ScheduleRetryPolicy::DegradeAfterLimit,
        retry_posture: "no retry scheduled in preview".to_owned(),
        reason_code: ScheduleRunReasonCode::PreviewReady,
        blocked_reason: String::new(),
        degraded_reason: String::new(),
        side_effects: "none".to_owned(),
        redaction_marker: "names_only".to_owned(),
    };

    preview.validate(now)?;
    assert_eq!(preview.reason_code.as_str(), "schedule.preview.ready");
    assert_eq!(preview.side_effects, "none");
    Ok(())
}

#[test]
fn schedule_run_preview_rejects_side_effect_claims() {
    use time::OffsetDateTime;
    use uuid::Uuid;
    use zen_agent_domain::{
        ScheduleIntentId, ScheduleMissedRunPolicy, ScheduleRetryPolicy,
        ScheduleRunPreview, ScheduleRunReasonCode, SchedulerGatePolicy,
    };

    let now = OffsetDateTime::UNIX_EPOCH;
    let preview = ScheduleRunPreview {
        schedule_intent_id: ScheduleIntentId(Uuid::from_u128(1)),
        watch_trigger_id: None,
        workspace_id: "workspace-1".to_owned(),
        goal_id: None,
        action_summary: "daily status report".to_owned(),
        recurrence_summary: "DAILY 09:00".to_owned(),
        timezone: "UTC".to_owned(),
        next_due_at: now + time::Duration::hours(1),
        upcoming_due_at: vec![],
        scheduler_gate_policy: SchedulerGatePolicy::Normal,
        scheduler_gate_reason: None,
        missed_run_policy: ScheduleMissedRunPolicy::SkipMissed,
        missed_run_outcome: "no missed run".to_owned(),
        retry_policy: ScheduleRetryPolicy::NoRetry,
        retry_posture: "none".to_owned(),
        reason_code: ScheduleRunReasonCode::PreviewReady,
        blocked_reason: String::new(),
        degraded_reason: String::new(),
        side_effects: "creates_run".to_owned(),
        redaction_marker: "names_only".to_owned(),
    };

    let err = preview.validate(now).unwrap_err();
    assert!(err.to_string().contains("side effects must be none"));
}
