use super::*;

impl StewardshipService {
    pub(crate) async fn list_schedule_intents(
        &self,
        workspace_id: &str,
        state: Option<String>,
        limit: usize,
    ) -> Result<Vec<ScheduleIntentSnapshot>> {
        self.deps
            .stewardship
            .list_schedule_intents(workspace_id, state.as_deref(), limit)
            .await?
            .into_iter()
            .map(build_schedule_intent_snapshot)
            .collect()
    }

    pub(crate) async fn get_schedule_intent(
        &self,
        schedule_intent_id: &str,
    ) -> Result<Option<ScheduleIntentSnapshot>> {
        let schedule_intent_id =
            zen_agent_domain::ScheduleIntentId(Uuid::parse_str(schedule_intent_id)?);
        self.deps
            .stewardship
            .get_schedule_intent(&schedule_intent_id)
            .await?
            .map(build_schedule_intent_snapshot)
            .transpose()
    }

    pub(crate) async fn preview_schedule(
        &self,
        request: PreviewScheduleRequest,
    ) -> Result<Option<ScheduleRunPreviewSnapshot>> {
        preview_schedule_snapshot(self.deps.stewardship.as_ref(), request).await
    }

    pub(crate) async fn list_upcoming_schedules(
        &self,
        request: ListUpcomingSchedulesRequest,
    ) -> Result<Vec<ScheduleRunPreviewSnapshot>> {
        list_upcoming_schedule_snapshots(self.deps.stewardship.as_ref(), request).await
    }

    pub(crate) async fn cancel_schedule_intent(
        &self,
        schedule_intent_id: &str,
        reason: String,
    ) -> Result<Option<ScheduleIntentSnapshot>> {
        let schedule_intent_id =
            zen_agent_domain::ScheduleIntentId(Uuid::parse_str(schedule_intent_id)?);
        let Some(mut intent) = self
            .deps
            .stewardship
            .get_schedule_intent(&schedule_intent_id)
            .await?
        else {
            return Ok(None);
        };
        intent.cancel(reason, OffsetDateTime::now_utc());
        build_schedule_intent_snapshot(self.deps.stewardship.upsert_schedule_intent(intent).await?)
            .map(Some)
    }

    pub(crate) async fn approve_schedule_intent(
        &self,
        schedule_intent_id: &str,
        note: String,
    ) -> Result<Option<ScheduleIntentSnapshot>> {
        let schedule_intent_id =
            zen_agent_domain::ScheduleIntentId(Uuid::parse_str(schedule_intent_id)?);
        let Some(mut intent) = self
            .deps
            .stewardship
            .get_schedule_intent(&schedule_intent_id)
            .await?
        else {
            return Ok(None);
        };
        intent.approve(note, OffsetDateTime::now_utc());
        build_schedule_intent_snapshot(self.deps.stewardship.upsert_schedule_intent(intent).await?)
            .map(Some)
    }

    pub(crate) async fn reject_schedule_intent(
        &self,
        request: RejectScheduleIntentRequest,
    ) -> Result<Option<ScheduleIntentSnapshot>> {
        reject_schedule_intent_snapshot(
            self.deps.stewardship.as_ref(),
            request,
            OffsetDateTime::now_utc(),
        )
        .await
    }

    pub(crate) async fn pause_recurring_trigger(
        &self,
        request: PauseRecurringTriggerRequest,
    ) -> Result<Option<WatchTriggerSnapshot>> {
        let watch_trigger_id = WatchTriggerId(Uuid::parse_str(&request.watch_trigger_id)?);
        let Some(mut trigger) = self
            .deps
            .stewardship
            .get_watch_trigger(&watch_trigger_id)
            .await?
        else {
            return Ok(None);
        };
        if !trigger.is_recurring() {
            return Err(anyhow!("watch trigger is not recurring"));
        }
        trigger.pause(request.reason.clone(), OffsetDateTime::now_utc());
        let trigger = self.deps.stewardship.upsert_watch_trigger(trigger).await?;
        self.record_goal_memory_link_idempotent(
            trigger.goal_id.clone(),
            GoalMemoryLinkKind::WatchTrigger,
            trigger.watch_trigger_id.0.to_string(),
            format!(
                "Recurring watch trigger {} paused: {}",
                trigger.watch_trigger_id.0, request.reason
            ),
            format!("WATCH_TRIGGER_PAUSE:{}", trigger.watch_trigger_id.0),
            85,
        )
        .await?;
        build_watch_trigger_snapshot(trigger).map(Some)
    }

    pub(crate) async fn resume_recurring_trigger(
        &self,
        request: ResumeRecurringTriggerRequest,
    ) -> Result<Option<WatchTriggerSnapshot>> {
        let watch_trigger_id = WatchTriggerId(Uuid::parse_str(&request.watch_trigger_id)?);
        let Some(mut trigger) = self
            .deps
            .stewardship
            .get_watch_trigger(&watch_trigger_id)
            .await?
        else {
            return Ok(None);
        };
        if !trigger.is_recurring() {
            return Err(anyhow!("watch trigger is not recurring"));
        }
        trigger.resume(OffsetDateTime::now_utc());
        let trigger = self.deps.stewardship.upsert_watch_trigger(trigger).await?;
        self.record_goal_memory_link_idempotent(
            trigger.goal_id.clone(),
            GoalMemoryLinkKind::WatchTrigger,
            trigger.watch_trigger_id.0.to_string(),
            format!(
                "Recurring watch trigger {} resumed: {}",
                trigger.watch_trigger_id.0, request.reason
            ),
            format!("WATCH_TRIGGER_RESUME:{}", trigger.watch_trigger_id.0),
            85,
        )
        .await?;
        build_watch_trigger_snapshot(trigger).map(Some)
    }

    pub(crate) async fn cancel_recurring_trigger(
        &self,
        request: CancelRecurringTriggerRequest,
    ) -> Result<Option<WatchTriggerSnapshot>> {
        let watch_trigger_id = WatchTriggerId(Uuid::parse_str(&request.watch_trigger_id)?);
        let Some(mut trigger) = self
            .deps
            .stewardship
            .get_watch_trigger(&watch_trigger_id)
            .await?
        else {
            return Ok(None);
        };
        if !trigger.is_recurring() {
            return Err(anyhow!("watch trigger is not recurring"));
        }
        trigger.cancel(request.reason.clone(), OffsetDateTime::now_utc());
        let trigger = self.deps.stewardship.upsert_watch_trigger(trigger).await?;
        self.record_goal_memory_link_idempotent(
            trigger.goal_id.clone(),
            GoalMemoryLinkKind::WatchTrigger,
            trigger.watch_trigger_id.0.to_string(),
            format!(
                "Recurring watch trigger {} canceled: {}",
                trigger.watch_trigger_id.0, request.reason
            ),
            format!("WATCH_TRIGGER_CANCEL:{}", trigger.watch_trigger_id.0),
            85,
        )
        .await?;
        build_watch_trigger_snapshot(trigger).map(Some)
    }

    pub(crate) async fn create_schedule_intent(
        &self,
        request: CreateScheduleIntentRequest,
    ) -> Result<ScheduleIntentSnapshot> {
        let now = OffsetDateTime::now_utc();
        let workspace_id = if request.workspace_id.trim().is_empty() {
            build_bootstrap_workspace().0
        } else {
            request.workspace_id.clone()
        };
        let guard_verdict = self
            .deps
            .prompt_guard
            .evaluate_prompt(PromptGuardRequest {
                workspace_id: workspace_id.clone(),
                session_id: None,
                task_id: None,
                source_kind: zen_agent_domain::PromptGuardSourceKind::ScheduleIntent,
                source_text: request.natural_language.clone(),
            })
            .await?;
        let parsed = parse_schedule_intent_text(&request.natural_language, now);
        let goal_id = request
            .goal_id
            .as_deref()
            .filter(|value| !value.trim().is_empty())
            .map(Uuid::parse_str)
            .transpose()?
            .map(StewardshipGoalId);
        let goal_proposal = if goal_id.is_none() {
            format!("Create goal for schedule intent: {}", parsed.action_summary)
        } else {
            String::new()
        };
        if let Some(goal_id) = &goal_id {
            let Some(goal) = self.deps.stewardship.get_goal(goal_id).await? else {
                return Err(anyhow!("stewardship goal not found"));
            };
            if goal.state.as_str() != "ACTIVE" {
                return Err(anyhow!("stewardship goal is not active"));
            }
        }
        if let Some(channel_id) = request.target_channel_id.as_deref() {
            if !channel_id.trim().is_empty()
                && !self
                    .deps
                    .channels
                    .stewardship_channel_exists(channel_id)
                    .await?
            {
                return Err(anyhow!("target channel not found"));
            }
        }
        let required_autonomy_level = AutonomyLevel::from_str(&request.required_autonomy_level)?;
        let workspace_level = self
            .deps
            .autonomy
            .get_stewardship_autonomy_level(&workspace_id)
            .await?;
        let mut intent = ScheduleIntent::new(
            ScheduleIntentId(Uuid::new_v4()),
            workspace_id,
            goal_id.clone(),
            goal_proposal,
            parsed.action_summary,
            parsed.recurrence,
            parsed.timezone,
            parsed.next_due_at,
            ScheduleIntentTargetAction::DraftReport,
            request
                .target_channel_id
                .filter(|value| !value.trim().is_empty()),
            request.allowed_tools,
            required_autonomy_level.clone(),
            request.natural_language,
            guard_verdict.outcome.as_str(),
            now,
        );
        intent.review_note = parsed.review_note;
        if guard_verdict.outcome != zen_agent_domain::PromptGuardVerdictOutcome::Allow {
            intent.block(
                format!(
                    "prompt guard {}: {}",
                    guard_verdict.outcome.as_str(),
                    guard_verdict.detail
                ),
                now,
            );
        } else if parsed.state == "CLARIFICATION_NEEDED" {
            intent.require_clarification(parsed.ambiguous_reason, now);
        } else if goal_id.is_none() {
            intent.require_review("schedule intent requires explicit goal confirmation", now);
        } else if autonomy_rank(&required_autonomy_level) > autonomy_rank(&workspace_level) {
            intent.require_review(
                format!(
                    "required autonomy {} exceeds workspace autonomy {}",
                    required_autonomy_level.as_str(),
                    workspace_level.as_str()
                ),
                now,
            );
        }
        let persisted = self.deps.stewardship.upsert_schedule_intent(intent).await?;
        if let Some(goal_id) = persisted.goal_id.clone() {
            self.record_goal_memory_link_idempotent(
                goal_id,
                GoalMemoryLinkKind::ScheduleIntent,
                persisted.schedule_intent_id.0.to_string(),
                format!(
                    "Schedule intent {} created with {}",
                    persisted.schedule_intent_id.0,
                    persisted.recurrence.summary()
                ),
                format!("SCHEDULE_INTENT:{}", persisted.schedule_intent_id.0),
                80,
            )
            .await?;
        }
        build_schedule_intent_snapshot(persisted)
    }

    pub(crate) async fn activate_schedule_intent(
        &self,
        request: ActivateScheduleIntentRequest,
    ) -> Result<ActivateScheduleIntentResult> {
        let schedule_intent_id = ScheduleIntentId(Uuid::parse_str(&request.schedule_intent_id)?);
        let Some(intent) = self
            .deps
            .stewardship
            .get_schedule_intent(&schedule_intent_id)
            .await?
        else {
            return Err(anyhow!("schedule intent not found"));
        };
        if intent.state != ScheduleIntentState::Approved {
            return Err(anyhow!("schedule intent is not approved"));
        }
        if intent.review_state.as_str() != "APPROVED" {
            return Err(anyhow!("schedule intent review is not approved"));
        }
        let Some(goal_id) = intent.goal_id.clone() else {
            return Err(anyhow!("approved schedule intent requires goal id"));
        };
        let Some(goal) = self.deps.stewardship.get_goal(&goal_id).await? else {
            return Err(anyhow!("stewardship goal not found"));
        };
        if goal.state.as_str() != "ACTIVE" {
            return Err(anyhow!("stewardship goal is not active"));
        }

        let existing = self
            .deps
            .stewardship
            .list_watch_triggers_for_goal(&goal_id, 100)
            .await?
            .into_iter()
            .find(|trigger| {
                trigger.origin_schedule_intent_id.as_ref() == Some(&schedule_intent_id)
                    && trigger.is_recurring()
                    && trigger.state != WatchTriggerState::Canceled
            });
        if let Some(trigger) = existing {
            return Ok(ActivateScheduleIntentResult {
                schedule_intent: build_schedule_intent_snapshot_with_trigger_state(intent, true)?,
                follow_up_task_id: trigger.follow_up_task_id.0.to_string(),
                watch_trigger_id: trigger.watch_trigger_id.0.to_string(),
                created: false,
            });
        }

        let session = self.deps.sessions.create_stewardship_session().await?;
        let now = OffsetDateTime::now_utc();
        let activation_timezone = normalize_schedule_timezone(&intent.timezone)?;
        let activation_due_at = if intent.next_due_at > now {
            intent.next_due_at
        } else {
            RecurrenceCalculator
                .next_after(&intent.recurrence, &activation_timezone, now)?
                .scheduled_at
        };
        let follow_up = self
            .deps
            .stewardship
            .upsert_follow_up(FollowUpTask::new(
                FollowUpTaskId(Uuid::new_v4()),
                goal_id.clone(),
                session.session_id,
                intent.action_summary.clone(),
                now,
            ))
            .await?;
        let trigger = self
            .deps
            .stewardship
            .upsert_watch_trigger(WatchTrigger::recurring_time_due(
                Uuid::new_v4(),
                goal_id.clone(),
                follow_up.follow_up_task_id.clone(),
                schedule_intent_id.clone(),
                intent.recurrence.clone(),
                activation_timezone,
                activation_due_at,
                now,
            ))
            .await?;
        self.record_goal_memory_link_idempotent(
            goal_id.clone(),
            GoalMemoryLinkKind::ScheduleIntent,
            schedule_intent_id.0.to_string(),
            format!(
                "Schedule intent {} activated by operator: {}",
                schedule_intent_id.0, request.operator_note
            ),
            format!("SCHEDULE_INTENT:{}", schedule_intent_id.0),
            90,
        )
        .await?;
        self.record_goal_memory_link_idempotent(
            goal_id,
            GoalMemoryLinkKind::WatchTrigger,
            trigger.watch_trigger_id.0.to_string(),
            format!(
                "Recurring watch trigger {} created from schedule intent {}",
                trigger.watch_trigger_id.0, schedule_intent_id.0
            ),
            format!("WATCH_TRIGGER:{}", trigger.watch_trigger_id.0),
            90,
        )
        .await?;

        Ok(ActivateScheduleIntentResult {
            schedule_intent: build_schedule_intent_snapshot_with_trigger_state(intent, true)?,
            follow_up_task_id: follow_up.follow_up_task_id.0.to_string(),
            watch_trigger_id: trigger.watch_trigger_id.0.to_string(),
            created: true,
        })
    }

    pub(crate) async fn list_scheduled_automation_runs_for_goal(
        &self,
        goal_id: &str,
        limit: usize,
    ) -> Result<Vec<ScheduledAutomationRunSnapshot>> {
        let goal_id = StewardshipGoalId(Uuid::parse_str(goal_id)?);
        self.deps
            .stewardship
            .list_scheduled_automation_runs_for_goal(&goal_id, limit.clamp(1, 100))
            .await?
            .into_iter()
            .map(build_scheduled_automation_run_snapshot)
            .collect()
    }

    pub(crate) async fn execute_scheduled_automation_runs(
        &self,
        handoff: &dyn ScheduledAutomationHandoff,
        request: ExecuteScheduledAutomationRunsRequest,
    ) -> Result<ScheduledAutomationTickResult> {
        let execution =
            execute_due_scheduled_automation_runs(self.deps.stewardship.as_ref(), handoff, request)
                .await?;
        for run in &execution.runs {
            self.record_goal_memory_link_idempotent(
                run.goal_id.clone(),
                GoalMemoryLinkKind::ScheduledAutomationRun,
                run.scheduled_automation_run_id.0.to_string(),
                format!(
                    "Scheduled automation run {} {} for trigger {} run {}",
                    run.scheduled_automation_run_id.0,
                    run.state.as_str(),
                    run.watch_trigger_id.0,
                    run.trigger_run_count
                ),
                format!("SCHEDULED_AUTOMATION_RUN:{}", run.dedupe_key),
                90,
            )
            .await?;
        }
        let mut result =
            ScheduledAutomationTickResult::from_runs(execution.inspected_count, &execution.runs);
        result.deduped_count = execution.deduped_count;
        result.missed_count = execution.missed_count;
        result.claimed_count = execution.claimed_count;
        result.retry_scheduled_count = execution.retry_scheduled_count;
        result.dead_lettered_count = execution.dead_lettered_count;
        result.recovery_required_count = execution.recovery_required_count;
        result.reconciled_count = execution.reconciled_count;
        result.stale_fence_count = execution.stale_fence_count;
        Ok(result)
    }

    pub(crate) async fn execute_configured_scheduled_automation_runs(
        &self,
        handoff: &dyn ScheduledAutomationHandoff,
        workspace_id: Option<String>,
        holder_id: String,
        now: OffsetDateTime,
        worker: SchedulerWorkerConfig,
        retry: SchedulerRetryConfig,
    ) -> Result<ScheduledAutomationTickResult> {
        let execution = execute_configured_scheduled_automation_runs(
            self.deps.stewardship.as_ref(),
            handoff,
            ConfiguredScheduledAutomationRequest {
                workspace_id,
                holder_id,
                now,
                worker,
                retry,
            },
        )
        .await?;
        for run in &execution.runs {
            self.record_goal_memory_link_idempotent(
                run.goal_id.clone(),
                GoalMemoryLinkKind::ScheduledAutomationRun,
                run.scheduled_automation_run_id.0.to_string(),
                format!(
                    "Scheduled automation run {} {} for trigger {} run {}",
                    run.scheduled_automation_run_id.0,
                    run.state.as_str(),
                    run.watch_trigger_id.0,
                    run.trigger_run_count
                ),
                format!("SCHEDULED_AUTOMATION_RUN:{}", run.dedupe_key),
                90,
            )
            .await?;
        }
        let mut result =
            ScheduledAutomationTickResult::from_runs(execution.inspected_count, &execution.runs);
        result.deduped_count = execution.deduped_count;
        result.missed_count = execution.missed_count;
        result.claimed_count = execution.claimed_count;
        result.retry_scheduled_count = execution.retry_scheduled_count;
        result.dead_lettered_count = execution.dead_lettered_count;
        result.recovery_required_count = execution.recovery_required_count;
        result.reconciled_count = execution.reconciled_count;
        result.stale_fence_count = execution.stale_fence_count;
        Ok(result)
    }
}
