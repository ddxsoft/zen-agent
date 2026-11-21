use super::*;

#[async_trait]
impl StewardshipDiagnosticsReader for StewardshipService {
    async fn read_aggregated_session_diagnostics(
        &self,
        session_id: &SessionId,
        limit: usize,
    ) -> Result<AggregatedSessionDiagnosticsInput> {
        let goals = self
            .deps
            .stewardship
            .list_goals(Some("ACTIVE"), 100)
            .await?;
        for goal in goals {
            let candidate_follow_ups = self
                .deps
                .stewardship
                .list_follow_ups_for_goal(&goal.goal_id, 100)
                .await?;
            if !candidate_follow_ups
                .iter()
                .any(|follow_up| &follow_up.session_id == session_id)
            {
                continue;
            }

            let follow_ups = self
                .deps
                .stewardship
                .list_follow_ups_for_goal(&goal.goal_id, limit)
                .await?;
            let triggers = self
                .deps
                .stewardship
                .list_watch_triggers_for_goal(&goal.goal_id, limit)
                .await?;
            let goal_memory_links = self
                .deps
                .stewardship
                .list_goal_memory_links(&goal.goal_id, limit)
                .await?
                .into_iter()
                .map(build_goal_memory_link_snapshot)
                .collect::<Result<Vec<_>>>()?;

            return Ok(AggregatedSessionDiagnosticsInput {
                active_goal_id: Some(goal.goal_id),
                follow_up_count: follow_ups.len() as u32,
                ready_follow_up_count: follow_ups
                    .iter()
                    .filter(|follow_up| follow_up.state == FollowUpTaskState::Ready)
                    .count() as u32,
                watch_trigger_count: triggers.len() as u32,
                goal_memory_links,
            });
        }

        Ok(AggregatedSessionDiagnosticsInput::default())
    }

    async fn read_aggregated_goal_diagnostics(
        &self,
        goal_id: &StewardshipGoalId,
        limit: usize,
    ) -> Result<AggregatedGoalDiagnosticsInput> {
        let Some(goal) = self.deps.stewardship.get_goal(goal_id).await? else {
            return Err(anyhow!("stewardship goal not found"));
        };
        let follow_ups = self
            .deps
            .stewardship
            .list_follow_ups_for_goal(goal_id, limit)
            .await?;
        let triggers = self
            .deps
            .stewardship
            .list_watch_triggers_for_goal(goal_id, limit)
            .await?;
        let goal_memory_links = self
            .deps
            .stewardship
            .list_goal_memory_links(goal_id, limit)
            .await?
            .into_iter()
            .map(build_goal_memory_link_snapshot)
            .collect::<Result<Vec<_>>>()?;
        let session_id = follow_ups
            .first()
            .map(|follow_up| follow_up.session_id.0.to_string());
        let latest_task_id = goal_memory_links
            .iter()
            .find(|link| link.kind == "TASK")
            .map(|link| link.source_id.clone());

        Ok(AggregatedGoalDiagnosticsInput {
            workspace_id: goal.workspace_id,
            session_id,
            follow_up_count: follow_ups.len() as u32,
            ready_follow_up_count: follow_ups
                .iter()
                .filter(|follow_up| follow_up.state == FollowUpTaskState::Ready)
                .count() as u32,
            watch_trigger_count: triggers.len() as u32,
            goal_memory_links,
            latest_task_id,
        })
    }

    async fn inspect_session_memory_source_ordering(
        &self,
        session_id: &SessionId,
    ) -> Result<SessionMemorySourceOrderingDiagnosticsInput> {
        let active_goal_id = self.active_goal_id_for_session(session_id).await?;
        let source_ordering = if active_goal_id.is_some() {
            "GOAL -> SESSION -> WORKSPACE"
        } else {
            "SESSION"
        }
        .to_owned();

        Ok(SessionMemorySourceOrderingDiagnosticsInput {
            active_goal_id,
            source_ordering,
        })
    }

    async fn inspect_schedule_intent_diagnostics_for_workspace(
        &self,
        workspace_id: &str,
        limit: usize,
    ) -> Result<ScheduleIntentDiagnostics> {
        let intents = self
            .deps
            .stewardship
            .list_schedule_intents(workspace_id, None, limit)
            .await?;
        build_schedule_intent_diagnostics(intents)
    }

    async fn inspect_schedule_intent_diagnostics_for_goal(
        &self,
        goal_id: &StewardshipGoalId,
        limit: usize,
    ) -> Result<ScheduleIntentDiagnostics> {
        let intents = self
            .deps
            .stewardship
            .list_schedule_intents_for_goal(goal_id, limit)
            .await?;
        build_schedule_intent_diagnostics(intents)
    }

    async fn inspect_recurring_trigger_diagnostics_for_goal(
        &self,
        goal_id: &StewardshipGoalId,
        limit: usize,
    ) -> Result<RecurringTriggerDiagnostics> {
        let triggers = self
            .deps
            .stewardship
            .list_watch_triggers_for_goal(goal_id, limit)
            .await?;
        build_recurring_trigger_diagnostics(triggers, OffsetDateTime::now_utc())
    }

    async fn inspect_scheduled_automation_diagnostics_for_goal(
        &self,
        goal_id: &StewardshipGoalId,
        limit: usize,
    ) -> Result<ScheduledAutomationDiagnostics> {
        let runs = self
            .deps
            .stewardship
            .list_scheduled_automation_runs_for_goal(goal_id, limit)
            .await?;
        Ok(build_scheduled_automation_diagnostics(runs))
    }
}

fn build_schedule_intent_diagnostics(
    intents: Vec<ScheduleIntent>,
) -> Result<ScheduleIntentDiagnostics> {
    let pending_count = intents
        .iter()
        .filter(|intent| {
            matches!(
                intent.state.as_str(),
                "PENDING_REVIEW" | "REVIEW_NEEDED" | "CLARIFICATION_NEEDED"
            )
        })
        .count() as u32;
    let latest = intents.first();
    Ok(ScheduleIntentDiagnostics {
        count: intents.len() as u32,
        pending_count,
        latest_id: latest.map(|intent| intent.schedule_intent_id.0.to_string()),
        latest_state: latest.map(|intent| intent.state.as_str().to_owned()),
        latest_next_due_at: latest
            .map(|intent| format_rfc3339(intent.next_due_at))
            .transpose()?,
        degraded_reason: latest.and_then(|intent| {
            if !intent.blocked_reason.trim().is_empty() {
                Some(intent.blocked_reason.clone())
            } else if !intent.review_note.trim().is_empty()
                && intent.state.as_str() != "PENDING_REVIEW"
            {
                Some(intent.review_note.clone())
            } else {
                None
            }
        }),
    })
}

fn build_recurring_trigger_diagnostics(
    triggers: Vec<WatchTrigger>,
    now: OffsetDateTime,
) -> Result<RecurringTriggerDiagnostics> {
    let recurring = triggers
        .into_iter()
        .filter(|trigger| trigger.is_recurring())
        .collect::<Vec<_>>();
    let due_count = recurring
        .iter()
        .filter(|trigger| {
            trigger.state == WatchTriggerState::Active
                && trigger.due_at.is_some_and(|due_at| due_at <= now)
        })
        .count() as u32;
    let latest = recurring.first();
    Ok(RecurringTriggerDiagnostics {
        count: recurring.len() as u32,
        due_count,
        latest_id: latest.map(|trigger| trigger.watch_trigger_id.0.to_string()),
        latest_next_due_at: latest
            .and_then(|trigger| trigger.next_due_at)
            .map(format_rfc3339)
            .transpose()?,
        latest_last_fired_at: latest
            .and_then(|trigger| trigger.last_fired_at)
            .map(format_rfc3339)
            .transpose()?,
        latest_gate_policy: latest.map(|trigger| trigger.scheduler_gate_policy.as_str().to_owned()),
        latest_gate_reason: latest.and_then(|trigger| {
            trigger
                .scheduler_gate_reason
                .as_ref()
                .map(|reason| reason.as_str().to_owned())
        }),
        degraded_reason: latest.and_then(|trigger| {
            if !trigger.degraded_reason.trim().is_empty() {
                Some(trigger.degraded_reason.clone())
            } else if trigger.scheduler_gate_policy == SchedulerGatePolicy::Paused {
                Some("scheduler gate paused".to_owned())
            } else if trigger.scheduler_gate_policy == SchedulerGatePolicy::Throttled {
                Some("scheduler gate throttled".to_owned())
            } else {
                None
            }
        }),
    })
}

fn build_scheduled_automation_diagnostics(
    runs: Vec<ScheduledAutomationRun>,
) -> ScheduledAutomationDiagnostics {
    let latest = runs.first();
    ScheduledAutomationDiagnostics {
        count: runs.len() as u32,
        latest_run_id: latest.map(|run| run.scheduled_automation_run_id.0.to_string()),
        latest_state: latest.map(|run| run.state.as_str().to_owned()),
        latest_kind: latest.map(|run| run.kind.as_str().to_owned()),
        latest_autonomy_decision_kind: latest.map(|run| run.autonomy_decision_kind.clone()),
        latest_delivery_attempt_id: latest.and_then(|run| run.delivery_attempt_id.clone()),
        latest_tool_call_id: latest.and_then(|run| run.tool_call_id.clone()),
        latest_approval_request_id: latest.and_then(|run| run.approval_request_id.clone()),
        degraded_reason: latest.and_then(|run| {
            if !run.degraded_reason.trim().is_empty() {
                Some(run.degraded_reason.clone())
            } else if !run.blocked_reason.trim().is_empty() {
                Some(run.blocked_reason.clone())
            } else if matches!(
                run.state,
                ScheduledAutomationRunState::Blocked | ScheduledAutomationRunState::Degraded
            ) {
                Some(format!(
                    "scheduled automation {}",
                    run.state.as_str().to_ascii_lowercase()
                ))
            } else {
                None
            }
        }),
    }
}
