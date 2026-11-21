use super::*;

struct DraftResumeTriggerEvidence {
    trigger_kind: String,
    trigger_evidence: String,
}

fn build_draft_resume_prompt(
    goal: &StewardshipGoal,
    follow_up: &FollowUpTask,
    trigger: &DraftResumeTriggerEvidence,
    channel_evidence: Option<&ChannelPromptEvidenceSnapshot>,
) -> String {
    let mut prompt = format!(
        concat!(
            "DRAFT FOLLOW-UP RESUME\n",
            "goal_id: {}\n",
            "goal_title: {}\n",
            "follow_up_task_id: {}\n",
            "action_summary: {}\n",
            "ready_reason: {}\n",
            "trigger_kind: {}\n",
            "trigger_evidence: {}\n",
            "Create an operator-visible draft reply. Do not execute tools. Do not send externally."
        ),
        goal.goal_id.0,
        goal.title,
        follow_up.follow_up_task_id.0,
        follow_up.action_summary,
        follow_up.ready_reason,
        trigger.trigger_kind,
        trigger.trigger_evidence,
    );
    if let Some(channel_evidence) = channel_evidence {
        prompt.push_str(&format!(
            "\nchannel_adapter_id: {}\nexternal_thread_id: {}\nexternal_message_id: {}",
            channel_evidence.adapter_id,
            channel_evidence.external_thread_id,
            channel_evidence.external_message_id
        ));
    }
    prompt
}

impl StewardshipService {
    pub(crate) async fn manual_resume_follow_up(
        &self,
        follow_up_task_id: &str,
        reason: String,
    ) -> Result<FollowUpTaskSnapshot> {
        let follow_up_task_id = FollowUpTaskId(Uuid::parse_str(follow_up_task_id)?);
        let Some(mut follow_up) = self
            .deps
            .stewardship
            .get_follow_up(&follow_up_task_id)
            .await?
        else {
            return Err(anyhow!("follow-up task not found"));
        };
        let now = OffsetDateTime::now_utc();
        let ready_reason = format!("MANUAL resume: {reason}");
        let triggers = self
            .deps
            .stewardship
            .list_watch_triggers_for_goal(&follow_up.goal_id, 100)
            .await?;
        for mut trigger in triggers.into_iter().filter(|trigger| {
            trigger.follow_up_task_id == follow_up_task_id
                && trigger.kind == zen_agent_domain::WatchTriggerKind::Manual
                && trigger.state == WatchTriggerState::Active
        }) {
            trigger.fire(ready_reason.clone(), now);
            self.deps.stewardship.upsert_watch_trigger(trigger).await?;
        }
        follow_up.mark_ready(ready_reason, now);
        let follow_up = self.deps.stewardship.upsert_follow_up(follow_up).await?;
        self.record_goal_memory_link_idempotent(
            follow_up.goal_id.clone(),
            GoalMemoryLinkKind::FollowUpTask,
            follow_up.follow_up_task_id.0.to_string(),
            format!(
                "Follow-up task {} ready for session {}",
                follow_up.follow_up_task_id.0, follow_up.session_id.0
            ),
            format!("FOLLOW_UP_TASK:{}", follow_up.follow_up_task_id.0),
            85,
        )
        .await?;
        build_follow_up_snapshot(follow_up)
    }

    pub(crate) async fn draft_resume_follow_up(
        &self,
        handoff: &dyn DraftFollowUpResumeHandoff,
        request: DraftFollowUpResumeRequest,
    ) -> Result<DraftFollowUpResumeSnapshot> {
        let follow_up_task_id = FollowUpTaskId(Uuid::parse_str(&request.follow_up_task_id)?);
        let Some(follow_up) = self
            .deps
            .stewardship
            .get_follow_up(&follow_up_task_id)
            .await?
        else {
            return Err(anyhow!("follow-up task not found"));
        };
        if follow_up.state != FollowUpTaskState::Ready {
            return Err(anyhow!("follow-up task is not ready"));
        }
        let Some(goal) = self.deps.stewardship.get_goal(&follow_up.goal_id).await? else {
            return Err(anyhow!("stewardship goal not found"));
        };
        if goal.state.as_str() != "ACTIVE" {
            return Err(anyhow!("stewardship goal is not active"));
        }
        handoff.execute_draft_resume(follow_up, goal, request).await
    }

    pub(crate) async fn execute_draft_resume_handoff<E>(
        &self,
        executor: &E,
        follow_up: FollowUpTask,
        goal: StewardshipGoal,
        request: DraftFollowUpResumeRequest,
        reserved_task_id: Option<TaskId>,
    ) -> Result<DraftFollowUpResumeSnapshot>
    where
        E: DraftFollowUpResumeExecutionPort + ?Sized,
    {
        let Some(session) = self
            .deps
            .sessions
            .get_stewardship_session(&follow_up.session_id)
            .await?
        else {
            return Err(anyhow!("source session not found"));
        };
        if session.lifecycle_state == SessionLifecycleState::Interrupted {
            return Err(anyhow!("session interrupted"));
        }

        let channel_evidence = executor
            .latest_draft_resume_channel_evidence(&follow_up.session_id)
            .await?;
        let trigger = self
            .latest_follow_up_trigger_evidence(&follow_up)
            .await?
            .unwrap_or_else(|| DraftResumeTriggerEvidence {
                trigger_kind: "READY".to_owned(),
                trigger_evidence: follow_up.ready_reason.clone(),
            });
        let matching_scope = executor
            .find_matching_draft_delegation(
                &session.workspace_id,
                &follow_up.goal_id,
                channel_evidence
                    .as_ref()
                    .map(|value| value.adapter_id.as_str()),
            )
            .await?;
        let decision = executor
            .decide_draft_resume_autonomy(AutonomyDecisionRequest {
                workspace_id: session.workspace_id.clone(),
                goal_id: Some(goal.goal_id.0.to_string()),
                session_id: Some(session.session_id.0.to_string()),
                action_kind: "DRAFT_RESPONSE".to_owned(),
                channel_adapter_id: channel_evidence
                    .as_ref()
                    .map(|value| value.adapter_id.clone()),
                tool_name: None,
                reason: request.operator_reason.clone(),
            })
            .await?;

        if let Some(task_id) = reserved_task_id.as_ref() {
            if self.deps.tasks.get_task_record(task_id).await?.is_some() {
                return Ok(DraftFollowUpResumeSnapshot {
                    follow_up_task_id: follow_up.follow_up_task_id.0.to_string(),
                    goal_id: goal.goal_id.0.to_string(),
                    source_session_id: follow_up.session_id.0.to_string(),
                    draft_task_id: task_id.0.to_string(),
                    status: "DRAFT_CREATED".to_owned(),
                    autonomy_decision_kind: decision.decision_kind,
                    blocked_reason: String::new(),
                    delegation_scope_id: matching_scope
                        .as_ref()
                        .map(|scope| scope.delegation_scope_id.0.to_string())
                        .unwrap_or_default(),
                    channel_adapter_id: channel_evidence
                        .as_ref()
                        .map(|value| value.adapter_id.clone())
                        .unwrap_or_default(),
                    external_thread_id: channel_evidence
                        .as_ref()
                        .map(|value| value.external_thread_id.clone())
                        .unwrap_or_default(),
                    source_channel_message_id: channel_evidence
                        .as_ref()
                        .map(|value| value.external_message_id.clone())
                        .unwrap_or_default(),
                    trigger_evidence: trigger.trigger_evidence,
                });
            }
        }
        match decision.decision_kind.as_str() {
            "DRAFT_ONLY" | "ALLOWED" => {
                let prompt_text = build_draft_resume_prompt(
                    &goal,
                    &follow_up,
                    &trigger,
                    channel_evidence.as_ref(),
                );
                let guard_verdict = self
                    .deps
                    .prompt_guard
                    .evaluate_prompt(PromptGuardRequest {
                        workspace_id: session.workspace_id.clone(),
                        session_id: Some(session.session_id.0.to_string()),
                        task_id: None,
                        source_kind: PromptGuardSourceKind::ScheduledAutomationPrompt,
                        source_text: prompt_text.clone(),
                    })
                    .await?;
                if guard_verdict.outcome != PromptGuardVerdictOutcome::Allow {
                    let blocked_reason = match guard_verdict.outcome {
                        PromptGuardVerdictOutcome::Review => {
                            format!("prompt guard review required: {}", guard_verdict.detail)
                        }
                        PromptGuardVerdictOutcome::Block => {
                            format!("prompt guard blocked: {}", guard_verdict.detail)
                        }
                        PromptGuardVerdictOutcome::Allow => unreachable!(),
                    };
                    executor
                        .append_draft_resume_runtime_event(
                            &follow_up.session_id,
                            RuntimeEventKind::DraftFollowUpResumeBlocked,
                            serde_json::to_string(
                                &PromptExecutionWorkflow::draft_follow_up_resume_blocked_payload(
                                    follow_up.follow_up_task_id.0.to_string(),
                                    goal.goal_id.0.to_string(),
                                    follow_up.session_id.0.to_string(),
                                    decision.decision_kind.clone(),
                                    blocked_reason.clone(),
                                    trigger.trigger_evidence.clone(),
                                ),
                            )?,
                        )
                        .await?;
                    return Ok(DraftFollowUpResumeSnapshot {
                        follow_up_task_id: follow_up.follow_up_task_id.0.to_string(),
                        goal_id: goal.goal_id.0.to_string(),
                        source_session_id: follow_up.session_id.0.to_string(),
                        draft_task_id: String::new(),
                        status: "BLOCKED".to_owned(),
                        autonomy_decision_kind: decision.decision_kind,
                        blocked_reason,
                        delegation_scope_id: matching_scope
                            .as_ref()
                            .map(|scope| scope.delegation_scope_id.0.to_string())
                            .unwrap_or_default(),
                        channel_adapter_id: channel_evidence
                            .as_ref()
                            .map(|value| value.adapter_id.clone())
                            .unwrap_or_default(),
                        external_thread_id: channel_evidence
                            .as_ref()
                            .map(|value| value.external_thread_id.clone())
                            .unwrap_or_default(),
                        source_channel_message_id: channel_evidence
                            .as_ref()
                            .map(|value| value.external_message_id.clone())
                            .unwrap_or_default(),
                        trigger_evidence: trigger.trigger_evidence,
                    });
                }
                let result = executor
                    .execute_draft_resume_prepared_submit(PreparedSubmitForSessionInput {
                        ingress: crate::session::api::TrustedIngressContext::unclassified(),
                        session,
                        prompt_text,
                        skill_resolution: SkillAttachmentResolution::default(),
                        gateway_ingress: None,
                        channel_evidence: None,
                        prompt_mode: PromptExecutionMode::DraftOnlyNoTools,
                        reserved_task_id: reserved_task_id.clone(),
                    })
                    .await?;

                executor
                    .append_draft_resume_runtime_event(
                        &follow_up.session_id,
                        RuntimeEventKind::DraftFollowUpResumeCreated,
                        serde_json::to_string(
                            &PromptExecutionWorkflow::draft_follow_up_resume_created_payload(
                                follow_up.follow_up_task_id.0.to_string(),
                                goal.goal_id.0.to_string(),
                                follow_up.session_id.0.to_string(),
                                result.task_id.clone(),
                                trigger.trigger_kind.clone(),
                                trigger.trigger_evidence.clone(),
                                decision.decision_kind.clone(),
                                matching_scope
                                    .as_ref()
                                    .map(|scope| scope.delegation_scope_id.0.to_string()),
                                channel_evidence
                                    .as_ref()
                                    .map(|value| value.adapter_id.clone()),
                                channel_evidence
                                    .as_ref()
                                    .map(|value| value.external_thread_id.clone()),
                                channel_evidence
                                    .as_ref()
                                    .map(|value| value.external_message_id.clone()),
                            ),
                        )?,
                    )
                    .await?;
                self.record_goal_memory_link(
                    follow_up.goal_id.clone(),
                    GoalMemoryLinkKind::FollowUpTask,
                    follow_up.follow_up_task_id.0.to_string(),
                    format!(
                        "Follow-up task {} produced draft task {}",
                        follow_up.follow_up_task_id.0, result.task_id
                    ),
                    format!("FOLLOW_UP_TASK:{}", follow_up.follow_up_task_id.0),
                    90,
                )
                .await?;
                let draft_task_id = Uuid::parse_str(&result.task_id)?;
                self.record_goal_memory_link(
                    follow_up.goal_id.clone(),
                    GoalMemoryLinkKind::Task,
                    draft_task_id.to_string(),
                    format!(
                        "Draft task {} created from follow-up {}",
                        result.task_id, follow_up.follow_up_task_id.0
                    ),
                    format!("TASK:{draft_task_id}"),
                    90,
                )
                .await?;

                Ok(DraftFollowUpResumeSnapshot {
                    follow_up_task_id: follow_up.follow_up_task_id.0.to_string(),
                    goal_id: goal.goal_id.0.to_string(),
                    source_session_id: follow_up.session_id.0.to_string(),
                    draft_task_id: result.task_id,
                    status: "DRAFT_CREATED".to_owned(),
                    autonomy_decision_kind: decision.decision_kind,
                    blocked_reason: String::new(),
                    delegation_scope_id: matching_scope
                        .map(|scope| scope.delegation_scope_id.0.to_string())
                        .unwrap_or_default(),
                    channel_adapter_id: channel_evidence
                        .as_ref()
                        .map(|value| value.adapter_id.clone())
                        .unwrap_or_default(),
                    external_thread_id: channel_evidence
                        .as_ref()
                        .map(|value| value.external_thread_id.clone())
                        .unwrap_or_default(),
                    source_channel_message_id: channel_evidence
                        .as_ref()
                        .map(|value| value.external_message_id.clone())
                        .unwrap_or_default(),
                    trigger_evidence: trigger.trigger_evidence,
                })
            }
            "REQUIRES_APPROVAL" => {
                executor
                    .append_draft_resume_runtime_event(
                        &follow_up.session_id,
                        RuntimeEventKind::DraftFollowUpResumeApprovalEscalated,
                        serde_json::to_string(
                            &PromptExecutionWorkflow::draft_follow_up_resume_approval_escalated_payload(
                                follow_up.follow_up_task_id.0.to_string(),
                                goal.goal_id.0.to_string(),
                                follow_up.session_id.0.to_string(),
                                decision.decision_kind.clone(),
                                decision.reason.clone(),
                                trigger.trigger_evidence.clone(),
                            ),
                        )?,
                    )
                    .await?;
                Ok(DraftFollowUpResumeSnapshot {
                    follow_up_task_id: follow_up.follow_up_task_id.0.to_string(),
                    goal_id: goal.goal_id.0.to_string(),
                    source_session_id: follow_up.session_id.0.to_string(),
                    draft_task_id: String::new(),
                    status: "REQUIRES_APPROVAL".to_owned(),
                    autonomy_decision_kind: decision.decision_kind,
                    blocked_reason: decision.reason,
                    delegation_scope_id: matching_scope
                        .map(|scope| scope.delegation_scope_id.0.to_string())
                        .unwrap_or_default(),
                    channel_adapter_id: channel_evidence
                        .as_ref()
                        .map(|value| value.adapter_id.clone())
                        .unwrap_or_default(),
                    external_thread_id: channel_evidence
                        .as_ref()
                        .map(|value| value.external_thread_id.clone())
                        .unwrap_or_default(),
                    source_channel_message_id: channel_evidence
                        .as_ref()
                        .map(|value| value.external_message_id.clone())
                        .unwrap_or_default(),
                    trigger_evidence: trigger.trigger_evidence,
                })
            }
            _ => {
                executor
                    .append_draft_resume_runtime_event(
                        &follow_up.session_id,
                        RuntimeEventKind::DraftFollowUpResumeBlocked,
                        serde_json::to_string(
                            &PromptExecutionWorkflow::draft_follow_up_resume_blocked_payload(
                                follow_up.follow_up_task_id.0.to_string(),
                                goal.goal_id.0.to_string(),
                                follow_up.session_id.0.to_string(),
                                decision.decision_kind.clone(),
                                decision.reason.clone(),
                                trigger.trigger_evidence.clone(),
                            ),
                        )?,
                    )
                    .await?;
                Ok(DraftFollowUpResumeSnapshot {
                    follow_up_task_id: follow_up.follow_up_task_id.0.to_string(),
                    goal_id: goal.goal_id.0.to_string(),
                    source_session_id: follow_up.session_id.0.to_string(),
                    draft_task_id: String::new(),
                    status: "BLOCKED".to_owned(),
                    autonomy_decision_kind: decision.decision_kind,
                    blocked_reason: decision.reason,
                    delegation_scope_id: matching_scope
                        .map(|scope| scope.delegation_scope_id.0.to_string())
                        .unwrap_or_default(),
                    channel_adapter_id: channel_evidence
                        .as_ref()
                        .map(|value| value.adapter_id.clone())
                        .unwrap_or_default(),
                    external_thread_id: channel_evidence
                        .as_ref()
                        .map(|value| value.external_thread_id.clone())
                        .unwrap_or_default(),
                    source_channel_message_id: channel_evidence
                        .as_ref()
                        .map(|value| value.external_message_id.clone())
                        .unwrap_or_default(),
                    trigger_evidence: trigger.trigger_evidence,
                })
            }
        }
    }

    async fn latest_follow_up_trigger_evidence(
        &self,
        follow_up: &FollowUpTask,
    ) -> Result<Option<DraftResumeTriggerEvidence>> {
        let triggers = self
            .deps
            .stewardship
            .list_watch_triggers_for_goal(&follow_up.goal_id, 100)
            .await?;
        Ok(triggers
            .into_iter()
            .filter(|trigger| trigger.follow_up_task_id == follow_up.follow_up_task_id)
            .max_by_key(|trigger| trigger.updated_at)
            .map(|trigger| DraftResumeTriggerEvidence {
                trigger_kind: trigger.kind.as_str().to_owned(),
                trigger_evidence: if !trigger.fire_reason.is_empty() {
                    trigger.fire_reason
                } else {
                    follow_up.ready_reason.clone()
                },
            }))
    }

    pub(crate) async fn evaluate_follow_up_triggers(
        &self,
        now: OffsetDateTime,
        limit: usize,
    ) -> Result<FollowUpSchedulerTickResult> {
        let triggers = self
            .deps
            .stewardship
            .list_active_watch_triggers_due_before(now, limit)
            .await?;
        let mut fired_trigger_count = 0;
        let mut ready_follow_up_count = 0;
        let mut rescheduled_trigger_count = 0;
        let mut skipped_trigger_count = 0;
        let mut gated_trigger_count = 0;
        let mut degraded_trigger_count = 0;
        for mut trigger in triggers {
            if trigger.kind != WatchTriggerKind::Time || trigger.due_at.is_none_or(|due| due > now)
            {
                continue;
            }
            if trigger.is_recurring() {
                match trigger.scheduler_gate_policy {
                    SchedulerGatePolicy::Paused => {
                        trigger.mark_gate_delayed(
                            SchedulerGatePolicy::Paused,
                            trigger
                                .scheduler_gate_reason
                                .clone()
                                .unwrap_or(SchedulerGateReason::UserDisabled),
                            "scheduler gate paused recurring trigger",
                            now,
                        );
                        let trigger = self.deps.stewardship.upsert_watch_trigger(trigger).await?;
                        self.record_goal_memory_link_idempotent(
                            trigger.goal_id.clone(),
                            GoalMemoryLinkKind::WatchTrigger,
                            trigger.watch_trigger_id.0.to_string(),
                            format!(
                                "Recurring watch trigger {} skipped by scheduler gate PAUSED",
                                trigger.watch_trigger_id.0
                            ),
                            format!(
                                "WATCH_TRIGGER_GATE:{}:{}:{}",
                                trigger.watch_trigger_id.0,
                                trigger.scheduler_gate_policy.as_str(),
                                format_rfc3339(trigger.updated_at)?
                            ),
                            80,
                        )
                        .await?;
                        skipped_trigger_count += 1;
                        gated_trigger_count += 1;
                        continue;
                    }
                    SchedulerGatePolicy::Throttled => {
                        let delayed_due = now + Duration::minutes(15);
                        trigger.due_at = Some(delayed_due);
                        trigger.next_due_at = Some(delayed_due);
                        trigger.mark_gate_delayed(
                            SchedulerGatePolicy::Throttled,
                            trigger
                                .scheduler_gate_reason
                                .clone()
                                .unwrap_or(SchedulerGateReason::HostPressure),
                            "scheduler gate throttled recurring trigger",
                            now,
                        );
                        let trigger = self.deps.stewardship.upsert_watch_trigger(trigger).await?;
                        self.record_goal_memory_link_idempotent(
                            trigger.goal_id.clone(),
                            GoalMemoryLinkKind::WatchTrigger,
                            trigger.watch_trigger_id.0.to_string(),
                            format!(
                                "Recurring watch trigger {} delayed by scheduler gate THROTTLED",
                                trigger.watch_trigger_id.0
                            ),
                            format!(
                                "WATCH_TRIGGER_GATE:{}:{}:{}",
                                trigger.watch_trigger_id.0,
                                trigger.scheduler_gate_policy.as_str(),
                                format_rfc3339(trigger.updated_at)?
                            ),
                            80,
                        )
                        .await?;
                        skipped_trigger_count += 1;
                        gated_trigger_count += 1;
                        continue;
                    }
                    SchedulerGatePolicy::Aggressive | SchedulerGatePolicy::Normal => {}
                }
            }
            let Some(mut follow_up) = self
                .deps
                .stewardship
                .get_follow_up(&trigger.follow_up_task_id)
                .await?
            else {
                continue;
            };
            if trigger.is_recurring() {
                let Some(recurrence) = trigger.recurrence.clone() else {
                    continue;
                };
                let (missed_run_policy, timezone) = match trigger.origin_schedule_intent_id.as_ref()
                {
                    Some(intent_id) => {
                        match self.deps.stewardship.get_schedule_intent(intent_id).await? {
                            Some(intent) => (intent.missed_run_policy, intent.timezone),
                            None => (
                                ScheduleMissedRunPolicy::RunLatestOnly,
                                trigger.timezone.clone(),
                            ),
                        }
                    }
                    None => (
                        ScheduleMissedRunPolicy::RunLatestOnly,
                        trigger.timezone.clone(),
                    ),
                };
                let due_at = trigger.due_at.unwrap_or(now);
                let evaluation = match RecurrenceCalculator.evaluate_missed_runs(
                    &recurrence,
                    &timezone,
                    due_at,
                    now,
                    missed_run_policy,
                ) {
                    Ok(evaluation) => evaluation,
                    Err(error) => {
                        trigger.failure_count = trigger.failure_count.saturating_add(1);
                        trigger.degraded_reason = error.to_string();
                        let trigger = self.deps.stewardship.upsert_watch_trigger(trigger).await?;
                        self.record_goal_memory_link_idempotent(
                            trigger.goal_id.clone(),
                            GoalMemoryLinkKind::WatchTrigger,
                            trigger.watch_trigger_id.0.to_string(),
                            format!(
                                "Recurring watch trigger {} degraded: {}",
                                trigger.watch_trigger_id.0, trigger.degraded_reason
                            ),
                            format!(
                                "WATCH_TRIGGER_DEGRADED:{}:{}",
                                trigger.watch_trigger_id.0, trigger.failure_count
                            ),
                            70,
                        )
                        .await?;
                        degraded_trigger_count += 1;
                        continue;
                    }
                };
                let missed_run_evidence = format!(
                    "schedule.run.missed policy={} action={} scanned_count={} truncated={}",
                    missed_run_policy.as_str(),
                    evaluation.action.as_str(),
                    evaluation.scanned_count,
                    evaluation.truncated
                );
                match evaluation.action {
                    MissedRunAction::Skip | MissedRunAction::RequireReview => {
                        let expected_run_count = trigger.run_count;
                        let occurrence_due_at = trigger.due_at.unwrap_or(due_at);
                        let schedule_intent = match trigger.origin_schedule_intent_id.as_ref() {
                            Some(intent_id) => {
                                self.deps.stewardship.get_schedule_intent(intent_id).await?
                            }
                            None => None,
                        };
                        trigger.mark_recurring_fired(
                            "recurring TIME trigger missed run advanced",
                            evaluation.next_due_at,
                            now,
                        );
                        if evaluation.action == MissedRunAction::RequireReview {
                            trigger.mark_gate_delayed(
                                SchedulerGatePolicy::Paused,
                                SchedulerGateReason::Unknown,
                                missed_run_evidence.clone(),
                                now,
                            );
                        }
                        trigger.degraded_reason = missed_run_evidence.clone();
                        let mut reservation = build_scheduled_automation_reservation(
                            &trigger,
                            &follow_up,
                            schedule_intent.as_ref(),
                            now,
                        );
                        reservation.kind =
                            zen_agent_domain::ScheduledAutomationRunKind::ObserveOnly;
                        reservation.degraded_reason = missed_run_evidence.clone();
                        match self
                            .deps
                            .stewardship
                            .reserve_recurring_trigger_occurrence(
                                RecurringTriggerOccurrenceReservationRequest {
                                    watch_trigger_id: trigger.watch_trigger_id.clone(),
                                    expected_run_count,
                                    occurrence_due_at,
                                    next_due_at: evaluation.next_due_at,
                                    fired_at: now,
                                    fire_reason: "recurring TIME trigger missed run advanced"
                                        .to_owned(),
                                    degraded_reason: missed_run_evidence.clone(),
                                    reservation,
                                },
                            )
                            .await?
                        {
                            RecurringTriggerOccurrenceReservationOutcome::Reserved { .. } => {
                                rescheduled_trigger_count += 1;
                                skipped_trigger_count += 1;
                                if evaluation.action == MissedRunAction::RequireReview {
                                    gated_trigger_count += 1;
                                }
                            }
                            RecurringTriggerOccurrenceReservationOutcome::Existing { .. }
                            | RecurringTriggerOccurrenceReservationOutcome::StaleTrigger => {
                                skipped_trigger_count += 1;
                            }
                            RecurringTriggerOccurrenceReservationOutcome::NotFound => {
                                degraded_trigger_count += 1;
                            }
                        }
                        continue;
                    }
                    MissedRunAction::None | MissedRunAction::RunLatest => {
                        let expected_run_count = trigger.run_count;
                        let occurrence_due_at = trigger.due_at.unwrap_or(due_at);
                        let schedule_intent = match trigger.origin_schedule_intent_id.as_ref() {
                            Some(intent_id) => {
                                self.deps.stewardship.get_schedule_intent(intent_id).await?
                            }
                            None => None,
                        };
                        trigger.mark_recurring_fired(
                            "recurring TIME trigger fired",
                            evaluation.next_due_at,
                            now,
                        );
                        if evaluation.action == MissedRunAction::RunLatest {
                            trigger.degraded_reason = missed_run_evidence;
                        }
                        let reservation = build_scheduled_automation_reservation(
                            &trigger,
                            &follow_up,
                            schedule_intent.as_ref(),
                            now,
                        );
                        match self
                            .deps
                            .stewardship
                            .reserve_recurring_trigger_occurrence(
                                RecurringTriggerOccurrenceReservationRequest {
                                    watch_trigger_id: trigger.watch_trigger_id.clone(),
                                    expected_run_count,
                                    occurrence_due_at,
                                    next_due_at: evaluation.next_due_at,
                                    fired_at: now,
                                    fire_reason: "recurring TIME trigger fired".to_owned(),
                                    degraded_reason: trigger.degraded_reason.clone(),
                                    reservation,
                                },
                            )
                            .await?
                        {
                            RecurringTriggerOccurrenceReservationOutcome::Reserved {
                                trigger: persisted_trigger,
                                ..
                            } => {
                                follow_up.mark_ready("recurring TIME trigger fired", now);
                                self.deps.stewardship.upsert_follow_up(follow_up).await?;
                                fired_trigger_count += 1;
                                ready_follow_up_count += 1;
                                rescheduled_trigger_count += 1;
                                self.record_goal_memory_link_idempotent(
                                    persisted_trigger.goal_id.clone(),
                                    GoalMemoryLinkKind::WatchTrigger,
                                    persisted_trigger.watch_trigger_id.0.to_string(),
                                    format!(
                                        "Recurring watch trigger {} reserved run {} and rescheduled",
                                        persisted_trigger.watch_trigger_id.0,
                                        persisted_trigger.run_count
                                    ),
                                    format!(
                                        "WATCH_TRIGGER_FIRE:{}:{}",
                                        persisted_trigger.watch_trigger_id.0,
                                        persisted_trigger.run_count
                                    ),
                                    85,
                                )
                                .await?;
                            }
                            RecurringTriggerOccurrenceReservationOutcome::Existing { .. }
                            | RecurringTriggerOccurrenceReservationOutcome::StaleTrigger => {
                                skipped_trigger_count += 1;
                            }
                            RecurringTriggerOccurrenceReservationOutcome::NotFound => {
                                degraded_trigger_count += 1;
                            }
                        }
                        continue;
                    }
                }
            } else {
                trigger.fire("TIME trigger fired", now);
                follow_up.mark_ready("TIME trigger fired", now);
            }
            let persisted_trigger = self.deps.stewardship.upsert_watch_trigger(trigger).await?;
            let follow_up = self.deps.stewardship.upsert_follow_up(follow_up).await?;
            self.record_goal_memory_link_idempotent(
                follow_up.goal_id.clone(),
                GoalMemoryLinkKind::FollowUpTask,
                follow_up.follow_up_task_id.0.to_string(),
                format!(
                    "Follow-up task {} ready from TIME trigger",
                    follow_up.follow_up_task_id.0
                ),
                format!("FOLLOW_UP_TASK:{}", follow_up.follow_up_task_id.0),
                85,
            )
            .await?;
            if persisted_trigger.is_recurring() {
                self.record_goal_memory_link_idempotent(
                    persisted_trigger.goal_id.clone(),
                    GoalMemoryLinkKind::WatchTrigger,
                    persisted_trigger.watch_trigger_id.0.to_string(),
                    format!(
                        "Recurring watch trigger {} fired and rescheduled to {}",
                        persisted_trigger.watch_trigger_id.0,
                        persisted_trigger
                            .next_due_at
                            .map(format_rfc3339)
                            .transpose()?
                            .unwrap_or_default()
                    ),
                    format!(
                        "WATCH_TRIGGER_FIRE:{}:{}",
                        persisted_trigger.watch_trigger_id.0, persisted_trigger.run_count
                    ),
                    85,
                )
                .await?;
                if let Some(next_due_at) = persisted_trigger.next_due_at {
                    self.record_goal_memory_link_idempotent(
                        persisted_trigger.goal_id.clone(),
                        GoalMemoryLinkKind::WatchTrigger,
                        persisted_trigger.watch_trigger_id.0.to_string(),
                        format!(
                            "Recurring watch trigger {} rescheduled",
                            persisted_trigger.watch_trigger_id.0
                        ),
                        format!(
                            "WATCH_TRIGGER_RESCHEDULE:{}:{}",
                            persisted_trigger.watch_trigger_id.0,
                            format_rfc3339(next_due_at)?
                        ),
                        85,
                    )
                    .await?;
                }
            }
            fired_trigger_count += 1;
            ready_follow_up_count += 1;
        }
        Ok(FollowUpSchedulerTickResult {
            fired_trigger_count,
            ready_follow_up_count,
            rescheduled_trigger_count,
            skipped_trigger_count,
            gated_trigger_count,
            degraded_trigger_count,
        })
    }

    pub(crate) async fn fire_channel_message_watch_triggers(
        &self,
        channel_adapter_id: &str,
        external_thread_id: &str,
        external_message_id: &str,
        now: OffsetDateTime,
    ) -> Result<crate::stewardship::api::NonTimeTriggerFireResult> {
        let triggers = self
            .deps
            .stewardship
            .list_active_channel_message_watch_triggers(channel_adapter_id, external_thread_id, 100)
            .await?;
        let fire_reason = format!(
            "CHANNEL_MESSAGE fired: adapter={channel_adapter_id} thread={external_thread_id} message={external_message_id}"
        );
        let conflict_reason = format!(
            "CHANNEL_MESSAGE conflict: duplicate active trigger for thread {external_thread_id}"
        );
        self.fire_non_time_watch_triggers(triggers, fire_reason, conflict_reason, now)
            .await
    }

    pub(crate) async fn fire_task_outcome_watch_triggers(
        &self,
        task_id: &TaskId,
        task_state: &TaskLifecycleState,
        now: OffsetDateTime,
    ) -> Result<crate::stewardship::api::NonTimeTriggerFireResult> {
        if !is_terminal_task_state(task_state) {
            return Ok(crate::stewardship::api::NonTimeTriggerFireResult {
                fired_trigger_count: 0,
                ready_follow_up_count: 0,
                conflict_trigger_count: 0,
            });
        }
        let triggers = self
            .deps
            .stewardship
            .list_active_task_outcome_watch_triggers(task_id, 100)
            .await?;
        let fire_reason = format!(
            "TASK_OUTCOME fired: task_id={} state={}",
            task_id.0,
            task_state.as_str()
        );
        let conflict_reason = format!(
            "TASK_OUTCOME conflict: duplicate active trigger for task {}",
            task_id.0
        );
        self.fire_non_time_watch_triggers(triggers, fire_reason, conflict_reason, now)
            .await
    }

    async fn fire_non_time_watch_triggers(
        &self,
        triggers: Vec<WatchTrigger>,
        fire_reason: String,
        conflict_reason: String,
        now: OffsetDateTime,
    ) -> Result<crate::stewardship::api::NonTimeTriggerFireResult> {
        let mut fired_trigger_count = 0;
        let mut ready_follow_up_count = 0;
        let mut conflict_trigger_count = 0;
        let mut seen_follow_up_ids = std::collections::BTreeSet::new();
        for mut trigger in triggers {
            let follow_up_key = trigger.follow_up_task_id.0;
            if !seen_follow_up_ids.insert(follow_up_key) {
                trigger.cancel(conflict_reason.clone(), now);
                self.deps.stewardship.upsert_watch_trigger(trigger).await?;
                conflict_trigger_count += 1;
                continue;
            }
            let Some(mut follow_up) = self
                .deps
                .stewardship
                .get_follow_up(&trigger.follow_up_task_id)
                .await?
            else {
                continue;
            };
            if follow_up.state.as_str() != "PENDING" {
                trigger.cancel(
                    format!(
                        "{}; follow-up already {}",
                        conflict_reason,
                        follow_up.state.as_str()
                    ),
                    now,
                );
                self.deps.stewardship.upsert_watch_trigger(trigger).await?;
                conflict_trigger_count += 1;
                continue;
            }
            trigger.fire(fire_reason.clone(), now);
            follow_up.mark_ready(fire_reason.clone(), now);
            self.deps.stewardship.upsert_watch_trigger(trigger).await?;
            let follow_up = self.deps.stewardship.upsert_follow_up(follow_up).await?;
            self.record_goal_memory_link_idempotent(
                follow_up.goal_id.clone(),
                GoalMemoryLinkKind::FollowUpTask,
                follow_up.follow_up_task_id.0.to_string(),
                format!(
                    "Follow-up task {} ready from {}",
                    follow_up.follow_up_task_id.0, fire_reason
                ),
                format!("FOLLOW_UP_TASK:{}", follow_up.follow_up_task_id.0),
                85,
            )
            .await?;
            fired_trigger_count += 1;
            ready_follow_up_count += 1;
        }
        Ok(crate::stewardship::api::NonTimeTriggerFireResult {
            fired_trigger_count,
            ready_follow_up_count,
            conflict_trigger_count,
        })
    }
}
