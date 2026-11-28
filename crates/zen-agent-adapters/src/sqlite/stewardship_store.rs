use anyhow::{anyhow, Result};
use async_trait::async_trait;
use sqlx::Row;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    scheduled_action_identity, AutonomyLevel, FollowUpTask, FollowUpTaskId, FollowUpTaskState,
    GoalMemoryLink, GoalMemoryLinkId, GoalMemoryLinkKind, ScheduleIntent, ScheduleIntentId,
    ScheduleIntentRecurrence, ScheduleIntentReviewState, ScheduleIntentState,
    ScheduleIntentTargetAction, ScheduleMissedRunPolicy, ScheduleRetryPolicy, ScheduledActionState,
    ScheduledAutomationExecutionRecord, ScheduledAutomationRun, ScheduledAutomationRunId,
    ScheduledAutomationRunKind, ScheduledAutomationRunState, SchedulerClaim,
    SchedulerExecutionState, SchedulerFailureClass, SchedulerGatePolicy, SchedulerGateReason,
    SchedulerMutationOutcome, SchedulerRetryDisposition, SchedulerWorkKind, SessionId,
    StewardshipGoal, StewardshipGoalId, StewardshipGoalState, TaskId, WatchTrigger, WatchTriggerId,
    WatchTriggerKind, WatchTriggerState,
};
use zen_agent_ports::{
    ClaimedScheduledAutomationRun, RecurringTriggerOccurrenceReservationOutcome,
    RecurringTriggerOccurrenceReservationRequest, ScheduledAutomationClaimRequest,
    ScheduledAutomationCompletionRequest, ScheduledAutomationFailureRequest,
    ScheduledAutomationLeaseRenewRequest, ScheduledAutomationRecoveryRequest,
    ScheduledAutomationRecoverySummary, StewardshipStorePort,
};

use super::{
    session_store::{format_lease_timestamp, format_timestamp, parse_timestamp},
    SqliteRuntimeStateStore,
};

macro_rules! scheduled_automation_run_select_sql {
    ($clause:literal) => {
        concat!(
            "SELECT scheduled_automation_run_id, workspace_id, goal_id, follow_up_task_id, ",
            "watch_trigger_id, origin_schedule_intent_id, trigger_run_count, kind, state, ",
            "dedupe_key, action_summary, autonomy_level, autonomy_decision_kind, ",
            "scheduler_gate_policy, scheduler_gate_reason, prompt_guard_verdict, ",
            "approval_request_id, delivery_attempt_id, tool_call_id, draft_task_id, ",
            "audit_event_id, blocked_reason, degraded_reason, created_at, updated_at ",
            "FROM scheduled_automation_runs ",
            $clause
        )
    };
}

impl SqliteRuntimeStateStore {
    async fn get_scheduled_automation_run_by_id(
        &self,
        run_id: &ScheduledAutomationRunId,
    ) -> Result<Option<ScheduledAutomationRun>> {
        let row = sqlx::query(scheduled_automation_run_select_sql!(
            "WHERE scheduled_automation_run_id = ?1"
        ))
        .bind(run_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.map(map_scheduled_automation_run_row).transpose()
    }
}
#[async_trait]
impl StewardshipStorePort for SqliteRuntimeStateStore {
    async fn upsert_goal(&self, goal: StewardshipGoal) -> Result<StewardshipGoal> {
        goal.validate()?;
        sqlx::query(
            r#"
            INSERT INTO stewardship_goals (
                goal_id, workspace_id, title, success_criteria, stewardship_scope,
                state, close_reason, created_at, updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
            ON CONFLICT(goal_id) DO UPDATE SET
                workspace_id = excluded.workspace_id,
                title = excluded.title,
                success_criteria = excluded.success_criteria,
                stewardship_scope = excluded.stewardship_scope,
                state = excluded.state,
                close_reason = excluded.close_reason,
                updated_at = excluded.updated_at
            "#,
        )
        .bind(goal.goal_id.0.to_string())
        .bind(goal.workspace_id.clone())
        .bind(goal.title.clone())
        .bind(goal.success_criteria.clone())
        .bind(goal.stewardship_scope.clone())
        .bind(goal.state.as_str())
        .bind(goal.close_reason.clone())
        .bind(format_timestamp(goal.created_at)?)
        .bind(format_timestamp(goal.updated_at)?)
        .execute(&self.pool)
        .await?;
        Ok(goal)
    }

    async fn get_goal(&self, goal_id: &StewardshipGoalId) -> Result<Option<StewardshipGoal>> {
        let row = sqlx::query(
            r#"
            SELECT goal_id, workspace_id, title, success_criteria, stewardship_scope,
                   state, close_reason, created_at, updated_at
            FROM stewardship_goals
            WHERE goal_id = ?1
            "#,
        )
        .bind(goal_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.map(map_goal_row).transpose()
    }

    async fn list_goals(&self, state: Option<&str>, limit: usize) -> Result<Vec<StewardshipGoal>> {
        let rows = if let Some(state) = state {
            sqlx::query(
                r#"
                SELECT goal_id, workspace_id, title, success_criteria, stewardship_scope,
                       state, close_reason, created_at, updated_at
                FROM stewardship_goals
                WHERE state = ?1
                ORDER BY updated_at DESC, goal_id DESC
                LIMIT ?2
                "#,
            )
            .bind(state)
            .bind(limit as i64)
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query(
                r#"
                SELECT goal_id, workspace_id, title, success_criteria, stewardship_scope,
                       state, close_reason, created_at, updated_at
                FROM stewardship_goals
                ORDER BY updated_at DESC, goal_id DESC
                LIMIT ?1
                "#,
            )
            .bind(limit as i64)
            .fetch_all(&self.pool)
            .await?
        };
        rows.into_iter().map(map_goal_row).collect()
    }

    async fn upsert_follow_up(&self, follow_up: FollowUpTask) -> Result<FollowUpTask> {
        follow_up.validate()?;
        sqlx::query(
            r#"
            INSERT INTO follow_up_tasks (
                follow_up_task_id, goal_id, session_id, action_summary, state,
                ready_reason, cancel_reason, created_at, updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
            ON CONFLICT(follow_up_task_id) DO UPDATE SET
                goal_id = excluded.goal_id,
                session_id = excluded.session_id,
                action_summary = excluded.action_summary,
                state = excluded.state,
                ready_reason = excluded.ready_reason,
                cancel_reason = excluded.cancel_reason,
                updated_at = excluded.updated_at
            "#,
        )
        .bind(follow_up.follow_up_task_id.0.to_string())
        .bind(follow_up.goal_id.0.to_string())
        .bind(follow_up.session_id.0.to_string())
        .bind(follow_up.action_summary.clone())
        .bind(follow_up.state.as_str())
        .bind(follow_up.ready_reason.clone())
        .bind(follow_up.cancel_reason.clone())
        .bind(format_timestamp(follow_up.created_at)?)
        .bind(format_timestamp(follow_up.updated_at)?)
        .execute(&self.pool)
        .await?;
        Ok(follow_up)
    }

    async fn get_follow_up(
        &self,
        follow_up_task_id: &FollowUpTaskId,
    ) -> Result<Option<FollowUpTask>> {
        let row = sqlx::query(
            r#"
            SELECT follow_up_task_id, goal_id, session_id, action_summary, state,
                   ready_reason, cancel_reason, created_at, updated_at
            FROM follow_up_tasks
            WHERE follow_up_task_id = ?1
            "#,
        )
        .bind(follow_up_task_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.map(map_follow_up_row).transpose()
    }

    async fn list_follow_ups_for_goal(
        &self,
        goal_id: &StewardshipGoalId,
        limit: usize,
    ) -> Result<Vec<FollowUpTask>> {
        let rows = sqlx::query(
            r#"
            SELECT follow_up_task_id, goal_id, session_id, action_summary, state,
                   ready_reason, cancel_reason, created_at, updated_at
            FROM follow_up_tasks
            WHERE goal_id = ?1
            ORDER BY updated_at DESC, follow_up_task_id DESC
            LIMIT ?2
            "#,
        )
        .bind(goal_id.0.to_string())
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(map_follow_up_row).collect()
    }

    async fn list_ready_follow_ups(&self, limit: usize) -> Result<Vec<FollowUpTask>> {
        let rows = sqlx::query(
            r#"
            SELECT follow_up_task_id, goal_id, session_id, action_summary, state,
                   ready_reason, cancel_reason, created_at, updated_at
            FROM follow_up_tasks
            WHERE state = 'READY'
            ORDER BY updated_at DESC, follow_up_task_id DESC
            LIMIT ?1
            "#,
        )
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(map_follow_up_row).collect()
    }

    async fn upsert_watch_trigger(&self, trigger: WatchTrigger) -> Result<WatchTrigger> {
        trigger.validate()?;
        let (
            recurrence_kind,
            recurrence_hour,
            recurrence_minute,
            recurrence_weekday,
            recurrence_day_of_month,
            recurrence_cron,
        ) = optional_watch_recurrence_columns(trigger.recurrence.as_ref());
        sqlx::query(
            r#"
            INSERT INTO watch_triggers (
                watch_trigger_id, goal_id, follow_up_task_id, kind, state, due_at,
                origin_schedule_intent_id, recurrence_kind, recurrence_hour, recurrence_minute,
                recurrence_weekday, recurrence_day_of_month, recurrence_cron, timezone,
                next_due_at, last_fired_at, run_count, failure_count, scheduler_gate_policy,
                scheduler_gate_reason, pause_reason, degraded_reason, channel_adapter_id,
                external_thread_id, task_id, fire_reason, cancel_reason, created_at, updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28, ?29)
            ON CONFLICT(watch_trigger_id) DO UPDATE SET
                goal_id = excluded.goal_id,
                follow_up_task_id = excluded.follow_up_task_id,
                kind = excluded.kind,
                state = excluded.state,
                due_at = excluded.due_at,
                origin_schedule_intent_id = excluded.origin_schedule_intent_id,
                recurrence_kind = excluded.recurrence_kind,
                recurrence_hour = excluded.recurrence_hour,
                recurrence_minute = excluded.recurrence_minute,
                recurrence_weekday = excluded.recurrence_weekday,
                recurrence_day_of_month = excluded.recurrence_day_of_month,
                recurrence_cron = excluded.recurrence_cron,
                timezone = excluded.timezone,
                next_due_at = excluded.next_due_at,
                last_fired_at = excluded.last_fired_at,
                run_count = excluded.run_count,
                failure_count = excluded.failure_count,
                scheduler_gate_policy = excluded.scheduler_gate_policy,
                scheduler_gate_reason = excluded.scheduler_gate_reason,
                pause_reason = excluded.pause_reason,
                degraded_reason = excluded.degraded_reason,
                channel_adapter_id = excluded.channel_adapter_id,
                external_thread_id = excluded.external_thread_id,
                task_id = excluded.task_id,
                fire_reason = excluded.fire_reason,
                cancel_reason = excluded.cancel_reason,
                updated_at = excluded.updated_at
            "#,
        )
        .bind(trigger.watch_trigger_id.0.to_string())
        .bind(trigger.goal_id.0.to_string())
        .bind(trigger.follow_up_task_id.0.to_string())
        .bind(trigger.kind.as_str())
        .bind(trigger.state.as_str())
        .bind(format_optional_timestamp(trigger.due_at)?)
        .bind(
            trigger
                .origin_schedule_intent_id
                .as_ref()
                .map(|id| id.0.to_string()),
        )
        .bind(recurrence_kind)
        .bind(recurrence_hour)
        .bind(recurrence_minute)
        .bind(recurrence_weekday)
        .bind(recurrence_day_of_month)
        .bind(recurrence_cron)
        .bind(trigger.timezone.clone())
        .bind(format_optional_timestamp(trigger.next_due_at)?)
        .bind(format_optional_timestamp(trigger.last_fired_at)?)
        .bind(i64::from(trigger.run_count))
        .bind(i64::from(trigger.failure_count))
        .bind(trigger.scheduler_gate_policy.as_str())
        .bind(
            trigger
                .scheduler_gate_reason
                .as_ref()
                .map(SchedulerGateReason::as_str),
        )
        .bind(trigger.pause_reason.clone())
        .bind(trigger.degraded_reason.clone())
        .bind(trigger.channel_adapter_id.clone())
        .bind(trigger.external_thread_id.clone())
        .bind(
            trigger
                .task_id
                .as_ref()
                .map(|id| id.0.to_string())
                .unwrap_or_default(),
        )
        .bind(trigger.fire_reason.clone())
        .bind(trigger.cancel_reason.clone())
        .bind(format_timestamp(trigger.created_at)?)
        .bind(format_timestamp(trigger.updated_at)?)
        .execute(&self.pool)
        .await?;
        Ok(trigger)
    }

    async fn get_watch_trigger(
        &self,
        watch_trigger_id: &WatchTriggerId,
    ) -> Result<Option<WatchTrigger>> {
        let row = sqlx::query(
            r#"
            SELECT watch_trigger_id, goal_id, follow_up_task_id, kind, state, due_at,
                   origin_schedule_intent_id, recurrence_kind, recurrence_hour, recurrence_minute,
                   recurrence_weekday, recurrence_day_of_month, recurrence_cron, timezone,
                   next_due_at, last_fired_at, run_count, failure_count, scheduler_gate_policy,
                   scheduler_gate_reason, pause_reason, degraded_reason, channel_adapter_id,
                   external_thread_id, task_id, fire_reason, cancel_reason, created_at, updated_at
            FROM watch_triggers
            WHERE watch_trigger_id = ?1
            "#,
        )
        .bind(watch_trigger_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.map(map_watch_trigger_row).transpose()
    }

    async fn list_active_watch_triggers_due_before(
        &self,
        now: OffsetDateTime,
        limit: usize,
    ) -> Result<Vec<WatchTrigger>> {
        let rows = sqlx::query(
            r#"
            SELECT watch_trigger_id, goal_id, follow_up_task_id, kind, state, due_at,
                   origin_schedule_intent_id, recurrence_kind, recurrence_hour, recurrence_minute,
                   recurrence_weekday, recurrence_day_of_month, recurrence_cron, timezone,
                   next_due_at, last_fired_at, run_count, failure_count, scheduler_gate_policy,
                   scheduler_gate_reason, pause_reason, degraded_reason, channel_adapter_id,
                   external_thread_id, task_id, fire_reason, cancel_reason, created_at, updated_at
            FROM watch_triggers
            WHERE state = 'ACTIVE'
              AND kind = 'TIME'
              AND due_at IS NOT NULL
              AND due_at <= ?1
            ORDER BY due_at ASC, watch_trigger_id ASC
            LIMIT ?2
            "#,
        )
        .bind(format_timestamp(now)?)
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(map_watch_trigger_row).collect()
    }

    async fn list_active_channel_message_watch_triggers(
        &self,
        channel_adapter_id: &str,
        external_thread_id: &str,
        limit: usize,
    ) -> Result<Vec<WatchTrigger>> {
        let rows = sqlx::query(
            r#"
            SELECT watch_trigger_id, goal_id, follow_up_task_id, kind, state, due_at,
                   origin_schedule_intent_id, recurrence_kind, recurrence_hour, recurrence_minute,
                   recurrence_weekday, recurrence_day_of_month, recurrence_cron, timezone,
                   next_due_at, last_fired_at, run_count, failure_count, scheduler_gate_policy,
                   scheduler_gate_reason, pause_reason, degraded_reason, channel_adapter_id,
                   external_thread_id, task_id, fire_reason, cancel_reason, created_at, updated_at
            FROM watch_triggers
            WHERE state = 'ACTIVE'
              AND kind = 'CHANNEL_MESSAGE'
              AND channel_adapter_id = ?1
              AND external_thread_id = ?2
            ORDER BY updated_at ASC, watch_trigger_id ASC
            LIMIT ?3
            "#,
        )
        .bind(channel_adapter_id)
        .bind(external_thread_id)
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(map_watch_trigger_row).collect()
    }

    async fn list_active_task_outcome_watch_triggers(
        &self,
        task_id: &TaskId,
        limit: usize,
    ) -> Result<Vec<WatchTrigger>> {
        let rows = sqlx::query(
            r#"
            SELECT watch_trigger_id, goal_id, follow_up_task_id, kind, state, due_at,
                   origin_schedule_intent_id, recurrence_kind, recurrence_hour, recurrence_minute,
                   recurrence_weekday, recurrence_day_of_month, recurrence_cron, timezone,
                   next_due_at, last_fired_at, run_count, failure_count, scheduler_gate_policy,
                   scheduler_gate_reason, pause_reason, degraded_reason, channel_adapter_id,
                   external_thread_id, task_id, fire_reason, cancel_reason, created_at, updated_at
            FROM watch_triggers
            WHERE state = 'ACTIVE'
              AND kind = 'TASK_OUTCOME'
              AND task_id = ?1
            ORDER BY updated_at ASC, watch_trigger_id ASC
            LIMIT ?2
            "#,
        )
        .bind(task_id.0.to_string())
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(map_watch_trigger_row).collect()
    }

    async fn list_watch_triggers_for_goal(
        &self,
        goal_id: &StewardshipGoalId,
        limit: usize,
    ) -> Result<Vec<WatchTrigger>> {
        let rows = sqlx::query(
            r#"
            SELECT watch_trigger_id, goal_id, follow_up_task_id, kind, state, due_at,
                   origin_schedule_intent_id, recurrence_kind, recurrence_hour, recurrence_minute,
                   recurrence_weekday, recurrence_day_of_month, recurrence_cron, timezone,
                   next_due_at, last_fired_at, run_count, failure_count, scheduler_gate_policy,
                   scheduler_gate_reason, pause_reason, degraded_reason, channel_adapter_id,
                   external_thread_id, task_id, fire_reason, cancel_reason, created_at, updated_at
            FROM watch_triggers
            WHERE goal_id = ?1
            ORDER BY updated_at DESC, watch_trigger_id DESC
            LIMIT ?2
            "#,
        )
        .bind(goal_id.0.to_string())
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(map_watch_trigger_row).collect()
    }

    async fn upsert_schedule_intent(&self, intent: ScheduleIntent) -> Result<ScheduleIntent> {
        intent.validate()?;
        let (
            recurrence_hour,
            recurrence_minute,
            recurrence_weekday,
            recurrence_day_of_month,
            cron_expression,
        ) = schedule_recurrence_columns(&intent.recurrence);
        sqlx::query(
            r#"
            INSERT INTO schedule_intents (
                schedule_intent_id, workspace_id, goal_id, goal_proposal, action_summary,
                recurrence_kind, recurrence_hour, recurrence_minute, recurrence_weekday,
                recurrence_day_of_month, cron_expression, timezone, next_due_at, target_action,
                target_channel_id, allowed_tools_json, required_autonomy_level,
                missed_run_policy, retry_policy, source_text, prompt_guard_verdict, state,
                review_state, review_note, blocked_reason, cancel_reason, created_at, updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28)
            ON CONFLICT(schedule_intent_id) DO UPDATE SET
                workspace_id = excluded.workspace_id,
                goal_id = excluded.goal_id,
                goal_proposal = excluded.goal_proposal,
                action_summary = excluded.action_summary,
                recurrence_kind = excluded.recurrence_kind,
                recurrence_hour = excluded.recurrence_hour,
                recurrence_minute = excluded.recurrence_minute,
                recurrence_weekday = excluded.recurrence_weekday,
                recurrence_day_of_month = excluded.recurrence_day_of_month,
                cron_expression = excluded.cron_expression,
                timezone = excluded.timezone,
                next_due_at = excluded.next_due_at,
                target_action = excluded.target_action,
                target_channel_id = excluded.target_channel_id,
                allowed_tools_json = excluded.allowed_tools_json,
                required_autonomy_level = excluded.required_autonomy_level,
                missed_run_policy = excluded.missed_run_policy,
                retry_policy = excluded.retry_policy,
                source_text = excluded.source_text,
                prompt_guard_verdict = excluded.prompt_guard_verdict,
                state = excluded.state,
                review_state = excluded.review_state,
                review_note = excluded.review_note,
                blocked_reason = excluded.blocked_reason,
                cancel_reason = excluded.cancel_reason,
                updated_at = excluded.updated_at
            "#,
        )
        .bind(intent.schedule_intent_id.0.to_string())
        .bind(intent.workspace_id.clone())
        .bind(intent.goal_id.as_ref().map(|id| id.0.to_string()))
        .bind(intent.goal_proposal.clone())
        .bind(intent.action_summary.clone())
        .bind(intent.recurrence.kind())
        .bind(recurrence_hour)
        .bind(recurrence_minute)
        .bind(recurrence_weekday)
        .bind(recurrence_day_of_month)
        .bind(cron_expression)
        .bind(intent.timezone.clone())
        .bind(format_timestamp(intent.next_due_at)?)
        .bind(intent.target_action.as_str())
        .bind(intent.target_channel_id.clone().unwrap_or_default())
        .bind(serde_json::to_string(&intent.allowed_tools)?)
        .bind(intent.required_autonomy_level.as_str())
        .bind(intent.missed_run_policy.as_str())
        .bind(intent.retry_policy.as_str())
        .bind(intent.source_text.clone())
        .bind(intent.prompt_guard_verdict.clone())
        .bind(intent.state.as_str())
        .bind(intent.review_state.as_str())
        .bind(intent.review_note.clone())
        .bind(intent.blocked_reason.clone())
        .bind(intent.cancel_reason.clone())
        .bind(format_timestamp(intent.created_at)?)
        .bind(format_timestamp(intent.updated_at)?)
        .execute(&self.pool)
        .await?;
        Ok(intent)
    }

    async fn get_schedule_intent(
        &self,
        intent_id: &ScheduleIntentId,
    ) -> Result<Option<ScheduleIntent>> {
        let row = sqlx::query(
            r#"
            SELECT schedule_intent_id, workspace_id, goal_id, goal_proposal, action_summary,
                   recurrence_kind, recurrence_hour, recurrence_minute, recurrence_weekday,
                   recurrence_day_of_month, cron_expression, timezone, next_due_at,
                   target_action, target_channel_id, allowed_tools_json, required_autonomy_level,
                   missed_run_policy, retry_policy, source_text, prompt_guard_verdict, state, review_state, review_note,
                   blocked_reason, cancel_reason, created_at, updated_at
            FROM schedule_intents
            WHERE schedule_intent_id = ?1
            "#,
        )
        .bind(intent_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.map(map_schedule_intent_row).transpose()
    }

    async fn list_schedule_intents(
        &self,
        workspace_id: &str,
        state: Option<&str>,
        limit: usize,
    ) -> Result<Vec<ScheduleIntent>> {
        let rows = if let Some(state) = state {
            sqlx::query(
                r#"
                SELECT schedule_intent_id, workspace_id, goal_id, goal_proposal, action_summary,
                       recurrence_kind, recurrence_hour, recurrence_minute, recurrence_weekday,
                       recurrence_day_of_month, cron_expression, timezone, next_due_at,
                       target_action, target_channel_id, allowed_tools_json, required_autonomy_level,
                       missed_run_policy, retry_policy, source_text, prompt_guard_verdict, state, review_state, review_note,
                       blocked_reason, cancel_reason, created_at, updated_at
                FROM schedule_intents
                WHERE workspace_id = ?1 AND state = ?2
                ORDER BY updated_at DESC, schedule_intent_id DESC
                LIMIT ?3
                "#,
            )
            .bind(workspace_id)
            .bind(state)
            .bind(limit as i64)
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query(
                r#"
                SELECT schedule_intent_id, workspace_id, goal_id, goal_proposal, action_summary,
                       recurrence_kind, recurrence_hour, recurrence_minute, recurrence_weekday,
                       recurrence_day_of_month, cron_expression, timezone, next_due_at,
                       target_action, target_channel_id, allowed_tools_json, required_autonomy_level,
                       missed_run_policy, retry_policy, source_text, prompt_guard_verdict, state, review_state, review_note,
                       blocked_reason, cancel_reason, created_at, updated_at
                FROM schedule_intents
                WHERE workspace_id = ?1
                ORDER BY updated_at DESC, schedule_intent_id DESC
                LIMIT ?2
                "#,
            )
            .bind(workspace_id)
            .bind(limit as i64)
            .fetch_all(&self.pool)
            .await?
        };
        rows.into_iter().map(map_schedule_intent_row).collect()
    }

    async fn list_schedule_intents_for_goal(
        &self,
        goal_id: &StewardshipGoalId,
        limit: usize,
    ) -> Result<Vec<ScheduleIntent>> {
        let rows = sqlx::query(
            r#"
            SELECT schedule_intent_id, workspace_id, goal_id, goal_proposal, action_summary,
                   recurrence_kind, recurrence_hour, recurrence_minute, recurrence_weekday,
                   recurrence_day_of_month, cron_expression, timezone, next_due_at,
                   target_action, target_channel_id, allowed_tools_json, required_autonomy_level,
                   missed_run_policy, retry_policy, source_text, prompt_guard_verdict, state, review_state, review_note,
                   blocked_reason, cancel_reason, created_at, updated_at
            FROM schedule_intents
            WHERE goal_id = ?1
            ORDER BY updated_at DESC, schedule_intent_id DESC
            LIMIT ?2
            "#,
        )
        .bind(goal_id.0.to_string())
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(map_schedule_intent_row).collect()
    }

    async fn reserve_recurring_trigger_occurrence(
        &self,
        request: RecurringTriggerOccurrenceReservationRequest,
    ) -> Result<RecurringTriggerOccurrenceReservationOutcome> {
        anyhow::ensure!(
            !request.fire_reason.trim().is_empty(),
            "recurring trigger fire reason is required"
        );
        anyhow::ensure!(
            request.next_due_at > request.occurrence_due_at,
            "recurring trigger next due must be after occurrence due"
        );
        request.reservation.validate()?;
        anyhow::ensure!(
            request.reservation.watch_trigger_id == request.watch_trigger_id,
            "reservation trigger does not match request"
        );
        anyhow::ensure!(
            request.reservation.trigger_run_count == request.expected_run_count.saturating_add(1),
            "reservation run count does not follow expected trigger revision"
        );
        let action_identity = scheduled_action_identity(
            &request.reservation.scheduled_automation_run_id,
            &request.reservation.kind,
        );
        let mut tx = self.pool.begin().await?;
        let changed = sqlx::query_scalar::<_, String>(
            r#"
            UPDATE watch_triggers
            SET run_count = run_count + 1,
                last_fired_at = ?1,
                due_at = ?2,
                next_due_at = ?2,
                fire_reason = ?3,
                degraded_reason = ?4,
                scheduler_gate_policy = ?8,
                scheduler_gate_reason = ?9,
                updated_at = ?1
            WHERE watch_trigger_id = ?5
              AND state = 'ACTIVE'
              AND kind = 'TIME'
              AND run_count = ?6
              AND due_at = ?7
            RETURNING watch_trigger_id
            "#,
        )
        .bind(format_timestamp(request.fired_at)?)
        .bind(format_timestamp(request.next_due_at)?)
        .bind(request.fire_reason.clone())
        .bind(request.degraded_reason.clone())
        .bind(request.watch_trigger_id.0.to_string())
        .bind(i64::from(request.expected_run_count))
        .bind(format_timestamp(request.occurrence_due_at)?)
        .bind(request.reservation.scheduler_gate_policy.clone())
        .bind(request.reservation.scheduler_gate_reason.clone())
        .fetch_optional(&mut *tx)
        .await?;

        if changed.is_none() {
            tx.rollback().await?;
            if let Some(run) = self
                .get_scheduled_automation_run_by_dedupe_key(&request.reservation.dedupe_key)
                .await?
            {
                let trigger = self
                    .get_watch_trigger(&request.watch_trigger_id)
                    .await?
                    .ok_or_else(|| anyhow!("watch trigger missing for existing reservation"))?;
                return Ok(RecurringTriggerOccurrenceReservationOutcome::Existing { trigger, run });
            }
            return Ok(
                if self
                    .get_watch_trigger(&request.watch_trigger_id)
                    .await?
                    .is_some()
                {
                    RecurringTriggerOccurrenceReservationOutcome::StaleTrigger
                } else {
                    RecurringTriggerOccurrenceReservationOutcome::NotFound
                },
            );
        }

        let run = &request.reservation;
        let inserted = sqlx::query_scalar::<_, String>(
            r#"
            INSERT INTO scheduled_automation_runs (
                scheduled_automation_run_id, workspace_id, goal_id, follow_up_task_id,
                watch_trigger_id, origin_schedule_intent_id, trigger_run_count, kind, state,
                dedupe_key, action_summary, autonomy_level, autonomy_decision_kind,
                scheduler_gate_policy, scheduler_gate_reason, prompt_guard_verdict,
                approval_request_id, delivery_attempt_id, tool_call_id, draft_task_id,
                audit_event_id, blocked_reason, degraded_reason, created_at, updated_at,
                execution_state, action_state, action_identity, attempt_count, max_attempts,
                fencing_token
            ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13,
                ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25,
                'READY', 'RESERVED', ?26, 0, 3, 0
            )
            ON CONFLICT(watch_trigger_id, trigger_run_count) DO NOTHING
            RETURNING scheduled_automation_run_id
            "#,
        )
        .bind(run.scheduled_automation_run_id.0.to_string())
        .bind(run.workspace_id.clone())
        .bind(run.goal_id.0.to_string())
        .bind(run.follow_up_task_id.0.to_string())
        .bind(run.watch_trigger_id.0.to_string())
        .bind(
            run.origin_schedule_intent_id
                .as_ref()
                .map(|id| id.0.to_string()),
        )
        .bind(i64::from(run.trigger_run_count))
        .bind(run.kind.as_str())
        .bind(run.state.as_str())
        .bind(run.dedupe_key.clone())
        .bind(run.action_summary.clone())
        .bind(run.autonomy_level.clone())
        .bind(run.autonomy_decision_kind.clone())
        .bind(run.scheduler_gate_policy.clone())
        .bind(run.scheduler_gate_reason.clone())
        .bind(run.prompt_guard_verdict.clone())
        .bind(run.approval_request_id.clone())
        .bind(run.delivery_attempt_id.clone())
        .bind(run.tool_call_id.clone())
        .bind(run.draft_task_id.clone())
        .bind(run.audit_event_id.clone())
        .bind(run.blocked_reason.clone())
        .bind(run.degraded_reason.clone())
        .bind(format_timestamp(run.created_at)?)
        .bind(format_timestamp(run.updated_at)?)
        .bind(action_identity)
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;

        let trigger = self
            .get_watch_trigger(&request.watch_trigger_id)
            .await?
            .ok_or_else(|| anyhow!("watch trigger missing after occurrence reservation"))?;
        let run = self
            .get_scheduled_automation_run_by_dedupe_key(&request.reservation.dedupe_key)
            .await?
            .ok_or_else(|| anyhow!("scheduled automation reservation missing after commit"))?;
        Ok(if inserted.is_some() {
            RecurringTriggerOccurrenceReservationOutcome::Reserved { trigger, run }
        } else {
            RecurringTriggerOccurrenceReservationOutcome::Existing { trigger, run }
        })
    }

    async fn claim_scheduled_automation_runs(
        &self,
        request: ScheduledAutomationClaimRequest,
    ) -> Result<Vec<ClaimedScheduledAutomationRun>> {
        if let Some(workspace_id) = request.workspace_id.as_deref() {
            anyhow::ensure!(
                !workspace_id.trim().is_empty(),
                "workspace_id cannot be empty"
            );
        }
        zen_agent_domain::validate_scheduler_claim_bounds(
            &request.holder_id,
            request.limit,
            request.max_attempts,
            request.lease_ttl,
            request.execution_timeout,
        )?;
        let lease_expires_at = request.now + request.lease_ttl;
        let execution_timeout_at = request.now + request.execution_timeout;
        let now = format_timestamp(request.now)?;
        let due_before = format_timestamp(request.due_before.min(request.now))?;
        let lease_expires_at = format_lease_timestamp(lease_expires_at)?;
        let execution_timeout_at = format_lease_timestamp(execution_timeout_at)?;
        let max_attempts = i64::from(request.max_attempts);
        let limit = i64::try_from(request.limit)?;
        let ids = if let Some(workspace_id) = request.workspace_id.as_deref() {
            sqlx::query_scalar::<_, String>(
                r#"
            UPDATE scheduled_automation_runs
            SET execution_state = 'CLAIMED',
                max_attempts = CASE WHEN attempt_count = 0 THEN ?5 ELSE max_attempts END,
                attempt_count = attempt_count + 1,
                next_attempt_at = NULL,
                claimed_by = ?1,
                lease_expires_at = ?3,
                last_heartbeat_at = ?2,
                execution_timeout_at = ?4,
                fencing_token = fencing_token + 1,
                updated_at = ?2
            WHERE scheduled_automation_run_id IN (
                SELECT r.scheduled_automation_run_id
                FROM scheduled_automation_runs r
                WHERE r.workspace_id = ?6
                  AND r.execution_state IN ('READY', 'RETRY_SCHEDULED')
                  AND r.attempt_count < r.max_attempts
                  AND COALESCE(r.next_attempt_at, r.created_at) <= ?8
                  AND (
                      r.follow_up_task_id IS NULL
                      OR NOT EXISTS (
                          SELECT 1
                          FROM follow_up_tasks f
                          JOIN sessions s ON s.session_id = f.session_id
                          WHERE f.follow_up_task_id = r.follow_up_task_id
                            AND s.owner_id != '00000000-0000-0000-0000-000000000000'
                            AND (
                                s.governance_stop_required != 0
                                OR NOT EXISTS (
                                    SELECT 1 FROM team_users u
                                    WHERE u.user_id = s.owner_id AND u.enabled = 1
                                )
                                OR (
                                    s.project_id IS NOT NULL
                                    AND NOT EXISTS (
                                        SELECT 1
                                        FROM team_projects p
                                        JOIN team_project_members m ON m.project_id = p.project_id
                                        WHERE p.project_id = s.project_id
                                          AND p.enabled = 1
                                          AND m.user_id = s.owner_id
                                    )
                                )
                            )
                      )
                  )
                  AND NOT EXISTS (
                      SELECT 1
                      FROM team_workspaces w
                      WHERE w.workspace_id = r.workspace_id
                        AND (
                            w.archived = 1
                            OR NOT EXISTS (
                                SELECT 1 FROM team_users u
                                WHERE u.user_id = w.owner_id AND u.enabled = 1
                            )
                            OR (
                                w.project_id IS NOT NULL
                                AND NOT EXISTS (
                                    SELECT 1
                                    FROM team_projects p
                                    JOIN team_project_members m ON m.project_id = p.project_id
                                    WHERE p.project_id = w.project_id
                                      AND p.enabled = 1
                                      AND m.user_id = w.owner_id
                                )
                            )
                        )
                  )
                ORDER BY COALESCE(r.next_attempt_at, r.created_at), r.created_at,
                         r.scheduled_automation_run_id
                LIMIT ?7
            )
              AND execution_state IN ('READY', 'RETRY_SCHEDULED')
            RETURNING scheduled_automation_run_id
            "#,
            )
            .bind(&request.holder_id)
            .bind(&now)
            .bind(&lease_expires_at)
            .bind(&execution_timeout_at)
            .bind(max_attempts)
            .bind(workspace_id)
            .bind(limit)
            .bind(&due_before)
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query_scalar::<_, String>(
                r#"
            UPDATE scheduled_automation_runs
            SET execution_state = 'CLAIMED',
                max_attempts = CASE WHEN attempt_count = 0 THEN ?5 ELSE max_attempts END,
                attempt_count = attempt_count + 1,
                next_attempt_at = NULL,
                claimed_by = ?1,
                lease_expires_at = ?3,
                last_heartbeat_at = ?2,
                execution_timeout_at = ?4,
                fencing_token = fencing_token + 1,
                updated_at = ?2
            WHERE scheduled_automation_run_id IN (
                SELECT r.scheduled_automation_run_id
                FROM scheduled_automation_runs r
                WHERE r.execution_state IN ('READY', 'RETRY_SCHEDULED')
                  AND r.attempt_count < r.max_attempts
                  AND COALESCE(r.next_attempt_at, r.created_at) <= ?7
                  AND (
                      r.follow_up_task_id IS NULL
                      OR NOT EXISTS (
                          SELECT 1
                          FROM follow_up_tasks f
                          JOIN sessions s ON s.session_id = f.session_id
                          WHERE f.follow_up_task_id = r.follow_up_task_id
                            AND s.owner_id != '00000000-0000-0000-0000-000000000000'
                            AND (
                                s.governance_stop_required != 0
                                OR NOT EXISTS (
                                    SELECT 1 FROM team_users u
                                    WHERE u.user_id = s.owner_id AND u.enabled = 1
                                )
                                OR (
                                    s.project_id IS NOT NULL
                                    AND NOT EXISTS (
                                        SELECT 1
                                        FROM team_projects p
                                        JOIN team_project_members m ON m.project_id = p.project_id
                                        WHERE p.project_id = s.project_id
                                          AND p.enabled = 1
                                          AND m.user_id = s.owner_id
                                    )
                                )
                            )
                      )
                  )
                  AND NOT EXISTS (
                      SELECT 1
                      FROM team_workspaces w
                      WHERE w.workspace_id = r.workspace_id
                        AND (
                            w.archived = 1
                            OR NOT EXISTS (
                                SELECT 1 FROM team_users u
                                WHERE u.user_id = w.owner_id AND u.enabled = 1
                            )
                            OR (
                                w.project_id IS NOT NULL
                                AND NOT EXISTS (
                                    SELECT 1
                                    FROM team_projects p
                                    JOIN team_project_members m ON m.project_id = p.project_id
                                    WHERE p.project_id = w.project_id
                                      AND p.enabled = 1
                                      AND m.user_id = w.owner_id
                                )
                            )
                        )
                  )
                ORDER BY COALESCE(r.next_attempt_at, r.created_at), r.created_at,
                         r.scheduled_automation_run_id
                LIMIT ?6
            )
              AND execution_state IN ('READY', 'RETRY_SCHEDULED')
            RETURNING scheduled_automation_run_id
            "#,
            )
            .bind(&request.holder_id)
            .bind(&now)
            .bind(&lease_expires_at)
            .bind(&execution_timeout_at)
            .bind(max_attempts)
            .bind(limit)
            .bind(&due_before)
            .fetch_all(&self.pool)
            .await?
        };
        let mut claimed = Vec::with_capacity(ids.len());
        for id in ids {
            let run_id = ScheduledAutomationRunId(Uuid::parse_str(&id)?);
            let execution = self
                .get_scheduled_automation_execution(&run_id)
                .await?
                .ok_or_else(|| anyhow!("claimed scheduled automation execution is missing"))?;
            let run = self
                .get_scheduled_automation_run_by_id(&run_id)
                .await?
                .ok_or_else(|| anyhow!("claimed scheduled automation run is missing"))?;
            let claim = SchedulerClaim {
                work_kind: SchedulerWorkKind::ScheduledAutomation,
                work_id: id,
                holder_id: execution
                    .claimed_by
                    .clone()
                    .ok_or_else(|| anyhow!("claimed scheduled automation holder is missing"))?,
                attempt_no: execution.attempt_count,
                lease_expires_at: execution
                    .lease_expires_at
                    .ok_or_else(|| anyhow!("claimed scheduled automation lease is missing"))?,
                fencing_token: execution.fencing_token,
            };
            claimed.push(ClaimedScheduledAutomationRun {
                run,
                claim,
                execution,
            });
        }
        Ok(claimed)
    }

    async fn get_scheduled_automation_execution(
        &self,
        run_id: &ScheduledAutomationRunId,
    ) -> Result<Option<ScheduledAutomationExecutionRecord>> {
        let row = sqlx::query(
            r#"
            SELECT scheduled_automation_run_id, execution_state, action_state, action_identity,
                   attempt_count, max_attempts, next_attempt_at, claimed_by, lease_expires_at,
                   last_heartbeat_at, fencing_token, execution_timeout_at, last_error_code,
                   failure_class, dead_lettered_at, recovery_note
            FROM scheduled_automation_runs
            WHERE scheduled_automation_run_id = ?1
            "#,
        )
        .bind(run_id.0.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.map(map_scheduled_automation_execution_row).transpose()
    }

    async fn begin_scheduled_automation_action(
        &self,
        claim: SchedulerClaim,
        now: OffsetDateTime,
    ) -> Result<SchedulerMutationOutcome> {
        if claim.work_kind != SchedulerWorkKind::ScheduledAutomation {
            return Ok(SchedulerMutationOutcome::InvalidState);
        }
        let lease_now = format_lease_timestamp(now)?;
        let now = format_timestamp(now)?;
        let result = sqlx::query(
            r#"
            UPDATE scheduled_automation_runs
            SET execution_state = 'EXECUTING', action_state = 'STARTED', updated_at = ?4
            WHERE scheduled_automation_run_id = ?1
              AND execution_state = 'CLAIMED'
              AND action_state = 'RESERVED'
              AND claimed_by = ?2
              AND fencing_token = ?3
              AND lease_expires_at > ?5
              AND execution_timeout_at > ?5
            "#,
        )
        .bind(&claim.work_id)
        .bind(&claim.holder_id)
        .bind(i64::try_from(claim.fencing_token)?)
        .bind(now)
        .bind(lease_now)
        .execute(&self.pool)
        .await?;
        if result.rows_affected() == 1 {
            Ok(SchedulerMutationOutcome::Applied)
        } else {
            classify_scheduled_automation_mutation_miss(&self.pool, &claim).await
        }
    }

    async fn renew_scheduled_automation_lease(
        &self,
        request: ScheduledAutomationLeaseRenewRequest,
    ) -> Result<SchedulerMutationOutcome> {
        if request.claim.work_kind != SchedulerWorkKind::ScheduledAutomation
            || request.renewed_until <= request.now
        {
            return Ok(SchedulerMutationOutcome::InvalidState);
        }
        let now = format_timestamp(request.now)?;
        let renewed_until = format_lease_timestamp(request.renewed_until)?;
        let result = sqlx::query(
            r#"
            UPDATE scheduled_automation_runs
            SET lease_expires_at = ?4, last_heartbeat_at = ?5, updated_at = ?5
            WHERE scheduled_automation_run_id = ?1
              AND execution_state IN ('CLAIMED', 'EXECUTING')
              AND claimed_by = ?2
              AND fencing_token = ?3
              AND lease_expires_at > ?6
              AND execution_timeout_at > ?6
              AND ?4 <= execution_timeout_at
            "#,
        )
        .bind(&request.claim.work_id)
        .bind(&request.claim.holder_id)
        .bind(i64::try_from(request.claim.fencing_token)?)
        .bind(renewed_until)
        .bind(now)
        .bind(format_lease_timestamp(request.now)?)
        .execute(&self.pool)
        .await?;
        if result.rows_affected() == 1 {
            Ok(SchedulerMutationOutcome::Applied)
        } else {
            classify_scheduled_automation_mutation_miss(&self.pool, &request.claim).await
        }
    }

    async fn complete_scheduled_automation_run(
        &self,
        request: ScheduledAutomationCompletionRequest,
    ) -> Result<SchedulerMutationOutcome> {
        if request.claim.work_kind != SchedulerWorkKind::ScheduledAutomation
            || request.outcome.scheduled_automation_run_id.0.to_string() != request.claim.work_id
        {
            return Ok(SchedulerMutationOutcome::InvalidState);
        }
        request.outcome.validate()?;
        let completed_at = format_timestamp(request.completed_at)?;
        let run = request.outcome;
        let result = sqlx::query(
            r#"
            UPDATE scheduled_automation_runs
            SET kind = ?4, state = ?5, autonomy_decision_kind = ?6,
                scheduler_gate_policy = ?7, scheduler_gate_reason = ?8,
                prompt_guard_verdict = ?9, approval_request_id = ?10,
                delivery_attempt_id = ?11, tool_call_id = ?12, draft_task_id = ?13,
                audit_event_id = ?14, blocked_reason = ?15, degraded_reason = ?16,
                execution_state = 'SUCCEEDED', action_state = 'COMPLETED',
                next_attempt_at = NULL, claimed_by = NULL, lease_expires_at = NULL,
                last_heartbeat_at = NULL, execution_timeout_at = NULL,
                last_error_code = NULL, sanitized_error = '', failure_class = NULL,
                dead_lettered_at = NULL, recovery_note = NULL, updated_at = ?17
            WHERE scheduled_automation_run_id = ?1
              AND execution_state = 'EXECUTING'
              AND action_state = 'STARTED'
              AND claimed_by = ?2
              AND fencing_token = ?3
              AND lease_expires_at > ?18
              AND execution_timeout_at > ?18
            "#,
        )
        .bind(&request.claim.work_id)
        .bind(&request.claim.holder_id)
        .bind(i64::try_from(request.claim.fencing_token)?)
        .bind(run.kind.as_str())
        .bind(run.state.as_str())
        .bind(run.autonomy_decision_kind)
        .bind(run.scheduler_gate_policy)
        .bind(run.scheduler_gate_reason)
        .bind(run.prompt_guard_verdict)
        .bind(run.approval_request_id)
        .bind(run.delivery_attempt_id)
        .bind(run.tool_call_id)
        .bind(run.draft_task_id)
        .bind(run.audit_event_id)
        .bind(run.blocked_reason)
        .bind(run.degraded_reason)
        .bind(completed_at)
        .bind(format_lease_timestamp(request.completed_at)?)
        .execute(&self.pool)
        .await?;
        if result.rows_affected() == 1 {
            Ok(SchedulerMutationOutcome::Applied)
        } else {
            classify_scheduled_automation_mutation_miss(&self.pool, &request.claim).await
        }
    }

    async fn fail_scheduled_automation_run(
        &self,
        request: ScheduledAutomationFailureRequest,
    ) -> Result<SchedulerMutationOutcome> {
        if request.claim.work_kind != SchedulerWorkKind::ScheduledAutomation {
            return Ok(SchedulerMutationOutcome::InvalidState);
        }
        anyhow::ensure!(
            request.sanitized_error.len() <= 256,
            "sanitized scheduler error exceeds 256 bytes"
        );
        let _retry_policy = request.retry_policy;
        let failed_at = format_timestamp(request.failed_at)?;
        let fence = i64::try_from(request.claim.fencing_token)?;
        let result = match request.retry_disposition {
            SchedulerRetryDisposition::RetryScheduled => {
                let Some(next_attempt_at) = request.next_attempt_at else {
                    return Ok(SchedulerMutationOutcome::InvalidState);
                };
                if next_attempt_at <= request.failed_at {
                    return Ok(SchedulerMutationOutcome::InvalidState);
                }
                sqlx::query(
                    r#"
                    UPDATE scheduled_automation_runs
                    SET execution_state = 'RETRY_SCHEDULED', action_state = 'RESERVED',
                        next_attempt_at = ?7, last_error_code = ?4,
                        sanitized_error = ?5, failure_class = ?6, recovery_note = ?8,
                        claimed_by = NULL, lease_expires_at = NULL,
                        last_heartbeat_at = NULL, execution_timeout_at = NULL,
                        updated_at = ?9
                    WHERE scheduled_automation_run_id = ?1
                      AND execution_state IN ('CLAIMED', 'EXECUTING')
                      AND claimed_by = ?2 AND fencing_token = ?3
                      AND lease_expires_at > ?10 AND execution_timeout_at > ?10
                      AND attempt_count < max_attempts
                    "#,
                )
                .bind(&request.claim.work_id)
                .bind(&request.claim.holder_id)
                .bind(fence)
                .bind(&request.error_code)
                .bind(&request.sanitized_error)
                .bind(request.failure_class.as_str())
                .bind(format_timestamp(next_attempt_at)?)
                .bind(request.recovery_note.as_deref())
                .bind(&failed_at)
                .bind(format_lease_timestamp(request.failed_at)?)
                .execute(&self.pool)
                .await?
            }
            SchedulerRetryDisposition::DeadLettered | SchedulerRetryDisposition::NoRetry => {
                sqlx::query(
                    r#"
                    UPDATE scheduled_automation_runs
                    SET execution_state = 'DEAD_LETTERED', next_attempt_at = NULL,
                        last_error_code = ?4, sanitized_error = ?5, failure_class = ?6,
                        recovery_note = ?7, dead_lettered_at = ?8,
                        claimed_by = NULL, lease_expires_at = NULL,
                        last_heartbeat_at = NULL, execution_timeout_at = NULL,
                        updated_at = ?8
                    WHERE scheduled_automation_run_id = ?1
                      AND execution_state IN ('CLAIMED', 'EXECUTING')
                      AND claimed_by = ?2 AND fencing_token = ?3
                      AND lease_expires_at > ?9 AND execution_timeout_at > ?9
                    "#,
                )
                .bind(&request.claim.work_id)
                .bind(&request.claim.holder_id)
                .bind(fence)
                .bind(&request.error_code)
                .bind(&request.sanitized_error)
                .bind(request.failure_class.as_str())
                .bind(request.recovery_note.as_deref())
                .bind(&failed_at)
                .bind(format_lease_timestamp(request.failed_at)?)
                .execute(&self.pool)
                .await?
            }
            SchedulerRetryDisposition::RecoveryRequired => {
                sqlx::query(
                    r#"
                    UPDATE scheduled_automation_runs
                    SET execution_state = 'RECOVERY_REQUIRED', action_state = 'OUTCOME_UNKNOWN',
                        next_attempt_at = NULL, last_error_code = ?4,
                        sanitized_error = ?5, failure_class = ?6, recovery_note = ?7,
                        claimed_by = NULL, lease_expires_at = NULL,
                        last_heartbeat_at = NULL, execution_timeout_at = NULL,
                        updated_at = ?8
                    WHERE scheduled_automation_run_id = ?1
                      AND execution_state IN ('CLAIMED', 'EXECUTING')
                      AND claimed_by = ?2 AND fencing_token = ?3
                      AND lease_expires_at > ?9 AND execution_timeout_at > ?9
                    "#,
                )
                .bind(&request.claim.work_id)
                .bind(&request.claim.holder_id)
                .bind(fence)
                .bind(&request.error_code)
                .bind(&request.sanitized_error)
                .bind(request.failure_class.as_str())
                .bind(request.recovery_note.as_deref())
                .bind(&failed_at)
                .bind(format_lease_timestamp(request.failed_at)?)
                .execute(&self.pool)
                .await?
            }
        };
        if result.rows_affected() == 1 {
            Ok(SchedulerMutationOutcome::Applied)
        } else {
            classify_scheduled_automation_mutation_miss(&self.pool, &request.claim).await
        }
    }

    async fn recover_expired_scheduled_automation_runs(
        &self,
        request: ScheduledAutomationRecoveryRequest,
    ) -> Result<ScheduledAutomationRecoverySummary> {
        anyhow::ensure!(
            (1..=100).contains(&request.limit),
            "recovery limit must be between 1 and 100"
        );
        let now = format_lease_timestamp(request.now)?;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let rows = sqlx::query(
            r#"
            SELECT scheduled_automation_run_id, kind, action_state, execution_state, attempt_count, max_attempts
            FROM scheduled_automation_runs
            WHERE execution_state IN ('CLAIMED', 'EXECUTING')
              AND (lease_expires_at <= ?1 OR execution_timeout_at <= ?1)
            ORDER BY COALESCE(lease_expires_at, execution_timeout_at), scheduled_automation_run_id
            LIMIT ?2
            "#,
        )
        .bind(&now)
        .bind(i64::try_from(request.limit)?)
        .fetch_all(&mut *tx)
        .await?;
        let mut summary = ScheduledAutomationRecoverySummary::default();
        for row in rows {
            let run_id = row.get::<String, _>("scheduled_automation_run_id");
            let kind = row.get::<&str, _>("kind");
            let execution_state =
                SchedulerExecutionState::parse(row.get::<&str, _>("execution_state"))?;
            let attempt = u32::try_from(row.get::<i64, _>("attempt_count"))?;
            let max_attempts = u32::try_from(row.get::<i64, _>("max_attempts"))?;
            let decision = scheduled_automation_recovery_decision(
                execution_state,
                row.get::<&str, _>("action_state"),
                kind,
                attempt,
                max_attempts,
            );
            if apply_expired_scheduled_automation_recovery(
                &mut tx,
                &run_id,
                execution_state,
                decision,
                request.now,
            )
            .await?
            {
                match decision {
                    zen_agent_domain::ExpiredLeaseRecoveryDecision::RetryScheduled { .. } => {
                        summary.retry_scheduled_count += 1;
                    }
                    zen_agent_domain::ExpiredLeaseRecoveryDecision::DeadLettered { .. } => {
                        summary.dead_lettered_count += 1;
                    }
                    zen_agent_domain::ExpiredLeaseRecoveryDecision::RecoveryRequired { .. } => {
                        summary.recovery_required_count += 1;
                    }
                    zen_agent_domain::ExpiredLeaseRecoveryDecision::NotRecoverable => {}
                }
            }
        }
        tx.commit().await?;
        Ok(summary)
    }
    async fn upsert_scheduled_automation_run(
        &self,
        run: ScheduledAutomationRun,
    ) -> Result<ScheduledAutomationRun> {
        run.validate()?;
        sqlx::query(
            r#"
            INSERT INTO scheduled_automation_runs (
                scheduled_automation_run_id, workspace_id, goal_id, follow_up_task_id,
                watch_trigger_id, origin_schedule_intent_id, trigger_run_count, kind, state,
                dedupe_key, action_summary, autonomy_level, autonomy_decision_kind,
                scheduler_gate_policy, scheduler_gate_reason, prompt_guard_verdict,
                approval_request_id, delivery_attempt_id, tool_call_id, draft_task_id,
                audit_event_id, blocked_reason, degraded_reason, created_at, updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25)
            ON CONFLICT(dedupe_key) DO UPDATE SET
                workspace_id = excluded.workspace_id,
                goal_id = excluded.goal_id,
                follow_up_task_id = excluded.follow_up_task_id,
                watch_trigger_id = excluded.watch_trigger_id,
                origin_schedule_intent_id = excluded.origin_schedule_intent_id,
                trigger_run_count = excluded.trigger_run_count,
                kind = excluded.kind,
                state = excluded.state,
                action_summary = excluded.action_summary,
                autonomy_level = excluded.autonomy_level,
                autonomy_decision_kind = excluded.autonomy_decision_kind,
                scheduler_gate_policy = excluded.scheduler_gate_policy,
                scheduler_gate_reason = excluded.scheduler_gate_reason,
                prompt_guard_verdict = excluded.prompt_guard_verdict,
                approval_request_id = excluded.approval_request_id,
                delivery_attempt_id = excluded.delivery_attempt_id,
                tool_call_id = excluded.tool_call_id,
                draft_task_id = excluded.draft_task_id,
                audit_event_id = excluded.audit_event_id,
                blocked_reason = excluded.blocked_reason,
                degraded_reason = excluded.degraded_reason,
                updated_at = excluded.updated_at
            RETURNING scheduled_automation_run_id, workspace_id, goal_id, follow_up_task_id,
                      watch_trigger_id, origin_schedule_intent_id, trigger_run_count, kind,
                      state, dedupe_key, action_summary, autonomy_level, autonomy_decision_kind,
                      scheduler_gate_policy, scheduler_gate_reason, prompt_guard_verdict,
                      approval_request_id, delivery_attempt_id, tool_call_id, draft_task_id,
                      audit_event_id, blocked_reason, degraded_reason, created_at, updated_at
            "#,
        )
        .bind(run.scheduled_automation_run_id.0.to_string())
        .bind(run.workspace_id.clone())
        .bind(run.goal_id.0.to_string())
        .bind(run.follow_up_task_id.0.to_string())
        .bind(run.watch_trigger_id.0.to_string())
        .bind(
            run.origin_schedule_intent_id
                .as_ref()
                .map(|id| id.0.to_string()),
        )
        .bind(i64::from(run.trigger_run_count))
        .bind(run.kind.as_str())
        .bind(run.state.as_str())
        .bind(run.dedupe_key.clone())
        .bind(run.action_summary.clone())
        .bind(run.autonomy_level.clone())
        .bind(run.autonomy_decision_kind.clone())
        .bind(run.scheduler_gate_policy.clone())
        .bind(run.scheduler_gate_reason.clone())
        .bind(run.prompt_guard_verdict.clone())
        .bind(run.approval_request_id.clone())
        .bind(run.delivery_attempt_id.clone())
        .bind(run.tool_call_id.clone())
        .bind(run.draft_task_id.clone())
        .bind(run.audit_event_id.clone())
        .bind(run.blocked_reason.clone())
        .bind(run.degraded_reason.clone())
        .bind(format_timestamp(run.created_at)?)
        .bind(format_timestamp(run.updated_at)?)
        .fetch_one(&self.pool)
        .await
        .map(map_scheduled_automation_run_row)?
    }

    async fn get_scheduled_automation_run_by_dedupe_key(
        &self,
        dedupe_key: &str,
    ) -> Result<Option<ScheduledAutomationRun>> {
        let row = sqlx::query(scheduled_automation_run_select_sql!(
            "WHERE dedupe_key = ?1"
        ))
        .bind(dedupe_key)
        .fetch_optional(&self.pool)
        .await?;
        row.map(map_scheduled_automation_run_row).transpose()
    }

    async fn list_scheduled_automation_runs_for_goal(
        &self,
        goal_id: &StewardshipGoalId,
        limit: usize,
    ) -> Result<Vec<ScheduledAutomationRun>> {
        let rows = sqlx::query(scheduled_automation_run_select_sql!(
            "WHERE goal_id = ?1 ORDER BY updated_at DESC, scheduled_automation_run_id DESC LIMIT ?2"
        ))
        .bind(goal_id.0.to_string())
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter()
            .map(map_scheduled_automation_run_row)
            .collect()
    }

    async fn list_scheduled_automation_candidates(
        &self,
        workspace_id: &str,
        limit: usize,
    ) -> Result<Vec<WatchTrigger>> {
        let rows = sqlx::query(
            r#"
            SELECT wt.watch_trigger_id, wt.goal_id, wt.follow_up_task_id, wt.kind, wt.state,
                   wt.due_at, wt.origin_schedule_intent_id, wt.recurrence_kind,
                   wt.recurrence_hour, wt.recurrence_minute, wt.recurrence_weekday,
                   wt.recurrence_day_of_month, wt.recurrence_cron, wt.timezone,
                   wt.next_due_at, wt.last_fired_at, wt.run_count, wt.failure_count,
                   wt.scheduler_gate_policy, wt.scheduler_gate_reason, wt.pause_reason,
                   wt.degraded_reason, wt.channel_adapter_id, wt.external_thread_id,
                   wt.task_id, wt.fire_reason, wt.cancel_reason, wt.created_at, wt.updated_at
            FROM watch_triggers wt
            INNER JOIN stewardship_goals sg ON sg.goal_id = wt.goal_id
            WHERE sg.workspace_id = ?1
              AND wt.kind = 'TIME'
              AND wt.recurrence_kind IS NOT NULL
              AND wt.run_count > 0
              AND wt.last_fired_at IS NOT NULL
              AND NOT EXISTS (
                SELECT 1
                FROM scheduled_automation_runs sar
                WHERE sar.watch_trigger_id = wt.watch_trigger_id
                  AND sar.trigger_run_count = wt.run_count
              )
            ORDER BY wt.last_fired_at ASC, wt.watch_trigger_id ASC
            LIMIT ?2
            "#,
        )
        .bind(workspace_id)
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(map_watch_trigger_row).collect()
    }

    async fn record_goal_memory_link(&self, link: GoalMemoryLink) -> Result<GoalMemoryLink> {
        link.validate()?;
        sqlx::query(
            r#"
            INSERT INTO goal_memory_links (
                goal_memory_link_id, goal_id, kind, source_id, source_description,
                dedupe_key, confidence, created_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
            ON CONFLICT(goal_id, dedupe_key) DO UPDATE SET
                source_description = excluded.source_description
            RETURNING goal_memory_link_id, goal_id, kind, source_id, source_description,
                      dedupe_key, confidence, created_at
            "#,
        )
        .bind(link.goal_memory_link_id.0.to_string())
        .bind(link.goal_id.0.to_string())
        .bind(link.kind.as_str())
        .bind(link.source_id.clone())
        .bind(link.source_description.clone())
        .bind(link.dedupe_key.clone())
        .bind(i64::from(link.confidence))
        .bind(format_timestamp(link.created_at)?)
        .fetch_one(&self.pool)
        .await
        .map(map_goal_memory_link_row)?
    }

    async fn list_goal_memory_links(
        &self,
        goal_id: &StewardshipGoalId,
        limit: usize,
    ) -> Result<Vec<GoalMemoryLink>> {
        let rows = sqlx::query(
            r#"
            SELECT goal_memory_link_id, goal_id, kind, source_id, source_description,
                   dedupe_key, confidence, created_at
            FROM goal_memory_links
            WHERE goal_id = ?1
            ORDER BY created_at DESC, goal_memory_link_id DESC
            LIMIT ?2
            "#,
        )
        .bind(goal_id.0.to_string())
        .bind(limit as i64)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(map_goal_memory_link_row).collect()
    }
}

fn map_goal_row(row: sqlx::sqlite::SqliteRow) -> Result<StewardshipGoal> {
    Ok(StewardshipGoal {
        goal_id: StewardshipGoalId(Uuid::parse_str(row.get::<&str, _>("goal_id"))?),
        workspace_id: row.get("workspace_id"),
        title: row.get("title"),
        success_criteria: row.get("success_criteria"),
        stewardship_scope: row.get("stewardship_scope"),
        state: parse_goal_state(row.get::<&str, _>("state"))?,
        close_reason: row.get("close_reason"),
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
    })
}

fn map_follow_up_row(row: sqlx::sqlite::SqliteRow) -> Result<FollowUpTask> {
    Ok(FollowUpTask {
        follow_up_task_id: FollowUpTaskId(Uuid::parse_str(
            row.get::<&str, _>("follow_up_task_id"),
        )?),
        goal_id: StewardshipGoalId(Uuid::parse_str(row.get::<&str, _>("goal_id"))?),
        session_id: SessionId(Uuid::parse_str(row.get::<&str, _>("session_id"))?),
        action_summary: row.get("action_summary"),
        state: parse_follow_up_state(row.get::<&str, _>("state"))?,
        ready_reason: row.get("ready_reason"),
        cancel_reason: row.get("cancel_reason"),
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
    })
}

fn map_watch_trigger_row(row: sqlx::sqlite::SqliteRow) -> Result<WatchTrigger> {
    let task_id: String = row.get("task_id");
    Ok(WatchTrigger {
        watch_trigger_id: WatchTriggerId(Uuid::parse_str(row.get::<&str, _>("watch_trigger_id"))?),
        goal_id: StewardshipGoalId(Uuid::parse_str(row.get::<&str, _>("goal_id"))?),
        follow_up_task_id: FollowUpTaskId(Uuid::parse_str(
            row.get::<&str, _>("follow_up_task_id"),
        )?),
        kind: parse_watch_trigger_kind(row.get::<&str, _>("kind"))?,
        state: parse_watch_trigger_state(row.get::<&str, _>("state"))?,
        due_at: parse_optional_timestamp(row.get::<Option<String>, _>("due_at"))?,
        origin_schedule_intent_id: row
            .get::<Option<String>, _>("origin_schedule_intent_id")
            .as_deref()
            .filter(|value| !value.trim().is_empty())
            .map(Uuid::parse_str)
            .transpose()?
            .map(ScheduleIntentId),
        recurrence: parse_optional_watch_recurrence(&row)?,
        timezone: row.get("timezone"),
        next_due_at: parse_optional_timestamp(row.get::<Option<String>, _>("next_due_at"))?,
        last_fired_at: parse_optional_timestamp(row.get::<Option<String>, _>("last_fired_at"))?,
        run_count: row.get::<i64, _>("run_count") as u32,
        failure_count: row.get::<i64, _>("failure_count") as u32,
        scheduler_gate_policy: parse_scheduler_gate_policy(
            row.get::<&str, _>("scheduler_gate_policy"),
        )?,
        scheduler_gate_reason: row
            .get::<Option<String>, _>("scheduler_gate_reason")
            .as_deref()
            .filter(|value| !value.trim().is_empty())
            .map(parse_scheduler_gate_reason)
            .transpose()?,
        pause_reason: row.get("pause_reason"),
        degraded_reason: row.get("degraded_reason"),
        channel_adapter_id: row.get("channel_adapter_id"),
        external_thread_id: row.get("external_thread_id"),
        task_id: if task_id.trim().is_empty() {
            None
        } else {
            Some(TaskId(Uuid::parse_str(&task_id)?))
        },
        fire_reason: row.get("fire_reason"),
        cancel_reason: row.get("cancel_reason"),
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
    })
}

fn map_goal_memory_link_row(row: sqlx::sqlite::SqliteRow) -> Result<GoalMemoryLink> {
    Ok(GoalMemoryLink {
        goal_memory_link_id: GoalMemoryLinkId(Uuid::parse_str(
            row.get::<&str, _>("goal_memory_link_id"),
        )?),
        goal_id: StewardshipGoalId(Uuid::parse_str(row.get::<&str, _>("goal_id"))?),
        kind: parse_goal_memory_link_kind(row.get::<&str, _>("kind"))?,
        source_id: row.get("source_id"),
        source_description: row.get("source_description"),
        dedupe_key: row.get("dedupe_key"),
        confidence: row.get::<i64, _>("confidence") as u8,
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
    })
}

async fn classify_scheduled_automation_mutation_miss(
    pool: &sqlx::SqlitePool,
    claim: &SchedulerClaim,
) -> Result<SchedulerMutationOutcome> {
    let row = sqlx::query(
        r#"
        SELECT claimed_by, fencing_token
        FROM scheduled_automation_runs
        WHERE scheduled_automation_run_id = ?1
        "#,
    )
    .bind(&claim.work_id)
    .fetch_optional(pool)
    .await?;
    let Some(row) = row else {
        return Ok(SchedulerMutationOutcome::NotFound);
    };
    let claimed_by = row.get::<Option<String>, _>("claimed_by");
    let fencing_token = u64::try_from(row.get::<i64, _>("fencing_token"))?;
    Ok(zen_agent_domain::classify_scheduler_fence_miss(
        claimed_by.as_deref(),
        fencing_token,
        &claim.holder_id,
        claim.fencing_token,
    ))
}
fn map_scheduled_automation_execution_row(
    row: sqlx::sqlite::SqliteRow,
) -> Result<ScheduledAutomationExecutionRecord> {
    let failure_class = row
        .get::<Option<String>, _>("failure_class")
        .map(|value| SchedulerFailureClass::parse(&value))
        .transpose()?;
    Ok(ScheduledAutomationExecutionRecord {
        scheduled_automation_run_id: ScheduledAutomationRunId(Uuid::parse_str(
            row.get::<&str, _>("scheduled_automation_run_id"),
        )?),
        execution_state: SchedulerExecutionState::parse(row.get::<&str, _>("execution_state"))?,
        action_state: ScheduledActionState::parse(row.get::<&str, _>("action_state"))?,
        action_identity: row.get("action_identity"),
        attempt_count: u32::try_from(row.get::<i64, _>("attempt_count"))?,
        max_attempts: u32::try_from(row.get::<i64, _>("max_attempts"))?,
        next_attempt_at: parse_optional_timestamp(row.get("next_attempt_at"))?,
        claimed_by: row.get("claimed_by"),
        lease_expires_at: parse_optional_timestamp(row.get("lease_expires_at"))?,
        last_heartbeat_at: parse_optional_timestamp(row.get("last_heartbeat_at"))?,
        fencing_token: u64::try_from(row.get::<i64, _>("fencing_token"))?,
        execution_timeout_at: parse_optional_timestamp(row.get("execution_timeout_at"))?,
        last_error_code: row.get("last_error_code"),
        failure_class,
        dead_lettered_at: parse_optional_timestamp(row.get("dead_lettered_at"))?,
        recovery_note: row.get("recovery_note"),
    })
}
fn map_scheduled_automation_run_row(
    row: sqlx::sqlite::SqliteRow,
) -> Result<ScheduledAutomationRun> {
    Ok(ScheduledAutomationRun {
        scheduled_automation_run_id: ScheduledAutomationRunId(Uuid::parse_str(
            row.get::<&str, _>("scheduled_automation_run_id"),
        )?),
        workspace_id: row.get("workspace_id"),
        goal_id: StewardshipGoalId(Uuid::parse_str(row.get::<&str, _>("goal_id"))?),
        follow_up_task_id: FollowUpTaskId(Uuid::parse_str(
            row.get::<&str, _>("follow_up_task_id"),
        )?),
        watch_trigger_id: WatchTriggerId(Uuid::parse_str(row.get::<&str, _>("watch_trigger_id"))?),
        origin_schedule_intent_id: row
            .get::<Option<String>, _>("origin_schedule_intent_id")
            .as_deref()
            .filter(|value| !value.trim().is_empty())
            .map(Uuid::parse_str)
            .transpose()?
            .map(ScheduleIntentId),
        trigger_run_count: row.get::<i64, _>("trigger_run_count") as u32,
        kind: parse_scheduled_automation_run_kind(row.get::<&str, _>("kind"))?,
        state: parse_scheduled_automation_run_state(row.get::<&str, _>("state"))?,
        dedupe_key: row.get("dedupe_key"),
        action_summary: row.get("action_summary"),
        autonomy_level: row.get("autonomy_level"),
        autonomy_decision_kind: row.get("autonomy_decision_kind"),
        scheduler_gate_policy: row.get("scheduler_gate_policy"),
        scheduler_gate_reason: row.get("scheduler_gate_reason"),
        prompt_guard_verdict: row.get("prompt_guard_verdict"),
        approval_request_id: row.get("approval_request_id"),
        delivery_attempt_id: row.get("delivery_attempt_id"),
        tool_call_id: row.get("tool_call_id"),
        draft_task_id: row.get("draft_task_id"),
        audit_event_id: row.get("audit_event_id"),
        blocked_reason: row.get("blocked_reason"),
        degraded_reason: row.get("degraded_reason"),
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
    })
}

fn map_schedule_intent_row(row: sqlx::sqlite::SqliteRow) -> Result<ScheduleIntent> {
    let goal_id: Option<String> = row.get("goal_id");
    let target_channel_id: String = row.get("target_channel_id");
    Ok(ScheduleIntent {
        schedule_intent_id: ScheduleIntentId(Uuid::parse_str(
            row.get::<&str, _>("schedule_intent_id"),
        )?),
        workspace_id: row.get("workspace_id"),
        goal_id: goal_id
            .as_deref()
            .filter(|value| !value.trim().is_empty())
            .map(Uuid::parse_str)
            .transpose()?
            .map(StewardshipGoalId),
        goal_proposal: row.get("goal_proposal"),
        action_summary: row.get("action_summary"),
        recurrence: parse_schedule_recurrence(&row)?,
        timezone: row.get("timezone"),
        next_due_at: parse_timestamp(row.get::<&str, _>("next_due_at"))?,
        target_action: parse_schedule_target_action(row.get::<&str, _>("target_action"))?,
        target_channel_id: if target_channel_id.trim().is_empty() {
            None
        } else {
            Some(target_channel_id)
        },
        allowed_tools: serde_json::from_str(row.get::<&str, _>("allowed_tools_json"))?,
        required_autonomy_level: AutonomyLevel::from_str(
            row.get::<&str, _>("required_autonomy_level"),
        )?,
        missed_run_policy: ScheduleMissedRunPolicy::parse(row.get::<&str, _>("missed_run_policy"))?,
        retry_policy: ScheduleRetryPolicy::parse(row.get::<&str, _>("retry_policy"))?,
        source_text: row.get("source_text"),
        prompt_guard_verdict: row.get("prompt_guard_verdict"),
        state: parse_schedule_intent_state(row.get::<&str, _>("state"))?,
        review_state: parse_schedule_intent_review_state(row.get::<&str, _>("review_state"))?,
        review_note: row.get("review_note"),
        blocked_reason: row.get("blocked_reason"),
        cancel_reason: row.get("cancel_reason"),
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
    })
}

fn schedule_recurrence_columns(
    recurrence: &ScheduleIntentRecurrence,
) -> (Option<i64>, Option<i64>, Option<i64>, Option<i64>, String) {
    match recurrence {
        ScheduleIntentRecurrence::Daily { hour, minute } => (
            Some(i64::from(*hour)),
            Some(i64::from(*minute)),
            None,
            None,
            String::new(),
        ),
        ScheduleIntentRecurrence::Weekly {
            weekday,
            hour,
            minute,
        } => (
            Some(i64::from(*hour)),
            Some(i64::from(*minute)),
            Some(i64::from(*weekday)),
            None,
            String::new(),
        ),
        ScheduleIntentRecurrence::Monthly {
            day_of_month,
            hour,
            minute,
        } => (
            Some(i64::from(*hour)),
            Some(i64::from(*minute)),
            None,
            Some(i64::from(*day_of_month)),
            String::new(),
        ),
        ScheduleIntentRecurrence::Cron { expression } => {
            (None, None, None, None, expression.clone())
        }
    }
}

type OptionalWatchRecurrenceColumns = (
    Option<&'static str>,
    Option<i64>,
    Option<i64>,
    Option<i64>,
    Option<i64>,
    Option<String>,
);

fn optional_watch_recurrence_columns(
    recurrence: Option<&ScheduleIntentRecurrence>,
) -> OptionalWatchRecurrenceColumns {
    match recurrence {
        Some(ScheduleIntentRecurrence::Daily { hour, minute }) => (
            Some("DAILY"),
            Some(i64::from(*hour)),
            Some(i64::from(*minute)),
            None,
            None,
            None,
        ),
        Some(ScheduleIntentRecurrence::Weekly {
            weekday,
            hour,
            minute,
        }) => (
            Some("WEEKLY"),
            Some(i64::from(*hour)),
            Some(i64::from(*minute)),
            Some(i64::from(*weekday)),
            None,
            None,
        ),
        Some(ScheduleIntentRecurrence::Monthly {
            day_of_month,
            hour,
            minute,
        }) => (
            Some("MONTHLY"),
            Some(i64::from(*hour)),
            Some(i64::from(*minute)),
            None,
            Some(i64::from(*day_of_month)),
            None,
        ),
        Some(ScheduleIntentRecurrence::Cron { expression }) => (
            Some("CRON"),
            None,
            None,
            None,
            None,
            Some(expression.clone()),
        ),
        None => (None, None, None, None, None, None),
    }
}

fn format_optional_timestamp(value: Option<OffsetDateTime>) -> Result<Option<String>> {
    value.map(format_timestamp).transpose()
}

fn parse_optional_timestamp(value: Option<String>) -> Result<Option<OffsetDateTime>> {
    value.as_deref().map(parse_timestamp).transpose()
}

fn parse_goal_state(value: &str) -> Result<StewardshipGoalState> {
    match value {
        "ACTIVE" => Ok(StewardshipGoalState::Active),
        "CLOSED" => Ok(StewardshipGoalState::Closed),
        "CANCELED" => Ok(StewardshipGoalState::Canceled),
        _ => Err(anyhow!("unknown stewardship goal state: {value}")),
    }
}

fn parse_follow_up_state(value: &str) -> Result<FollowUpTaskState> {
    match value {
        "PENDING" => Ok(FollowUpTaskState::Pending),
        "READY" => Ok(FollowUpTaskState::Ready),
        "RUNNING" => Ok(FollowUpTaskState::Running),
        "COMPLETED" => Ok(FollowUpTaskState::Completed),
        "CANCELED" => Ok(FollowUpTaskState::Canceled),
        "BLOCKED" => Ok(FollowUpTaskState::Blocked),
        _ => Err(anyhow!("unknown follow-up task state: {value}")),
    }
}

fn parse_watch_trigger_kind(value: &str) -> Result<WatchTriggerKind> {
    match value {
        "TIME" => Ok(WatchTriggerKind::Time),
        "CHANNEL_MESSAGE" => Ok(WatchTriggerKind::ChannelMessage),
        "TASK_OUTCOME" => Ok(WatchTriggerKind::TaskOutcome),
        "MANUAL" => Ok(WatchTriggerKind::Manual),
        _ => Err(anyhow!("unknown watch trigger kind: {value}")),
    }
}

fn parse_watch_trigger_state(value: &str) -> Result<WatchTriggerState> {
    match value {
        "ACTIVE" => Ok(WatchTriggerState::Active),
        "FIRED" => Ok(WatchTriggerState::Fired),
        "CANCELED" => Ok(WatchTriggerState::Canceled),
        _ => Err(anyhow!("unknown watch trigger state: {value}")),
    }
}

fn parse_goal_memory_link_kind(value: &str) -> Result<GoalMemoryLinkKind> {
    match value {
        "EXPERIENCE_RECORD" => Ok(GoalMemoryLinkKind::ExperienceRecord),
        "PROFILE_FACT" => Ok(GoalMemoryLinkKind::ProfileFact),
        "SKILL_VERSION" => Ok(GoalMemoryLinkKind::SkillVersion),
        "TASK" => Ok(GoalMemoryLinkKind::Task),
        "FOLLOW_UP_TASK" => Ok(GoalMemoryLinkKind::FollowUpTask),
        "CHANNEL_EVIDENCE" => Ok(GoalMemoryLinkKind::ChannelEvidence),
        "LEARNING_INTENT" => Ok(GoalMemoryLinkKind::LearningIntent),
        "MEMORY_EVIDENCE_CHUNK" => Ok(GoalMemoryLinkKind::MemoryEvidenceChunk),
        "SCHEDULE_INTENT" => Ok(GoalMemoryLinkKind::ScheduleIntent),
        "WATCH_TRIGGER" => Ok(GoalMemoryLinkKind::WatchTrigger),
        "SCHEDULED_AUTOMATION_RUN" => Ok(GoalMemoryLinkKind::ScheduledAutomationRun),
        _ => Err(anyhow!("unknown goal memory link kind: {value}")),
    }
}

fn parse_scheduled_automation_run_kind(value: &str) -> Result<ScheduledAutomationRunKind> {
    match value {
        "OBSERVE_ONLY" => Ok(ScheduledAutomationRunKind::ObserveOnly),
        "DRAFT_ONLY" => Ok(ScheduledAutomationRunKind::DraftOnly),
        "APPROVAL_REQUIRED" => Ok(ScheduledAutomationRunKind::ApprovalRequired),
        "SCOPED_CHANNEL_SEND" => Ok(ScheduledAutomationRunKind::ScopedChannelSend),
        "SCOPED_TOOL_EXECUTION" => Ok(ScheduledAutomationRunKind::ScopedToolExecution),
        _ => Err(anyhow!("unknown scheduled automation run kind: {value}")),
    }
}

fn parse_scheduled_automation_run_state(value: &str) -> Result<ScheduledAutomationRunState> {
    match value {
        "PENDING" => Ok(ScheduledAutomationRunState::Pending),
        "OBSERVED" => Ok(ScheduledAutomationRunState::Observed),
        "DRAFT_CREATED" => Ok(ScheduledAutomationRunState::DraftCreated),
        "APPROVAL_PENDING" => Ok(ScheduledAutomationRunState::ApprovalPending),
        "DELIVERY_QUEUED" => Ok(ScheduledAutomationRunState::DeliveryQueued),
        "TOOL_EXECUTED" => Ok(ScheduledAutomationRunState::ToolExecuted),
        "BLOCKED" => Ok(ScheduledAutomationRunState::Blocked),
        "DEGRADED" => Ok(ScheduledAutomationRunState::Degraded),
        _ => Err(anyhow!("unknown scheduled automation run state: {value}")),
    }
}

fn parse_optional_watch_recurrence(
    row: &sqlx::sqlite::SqliteRow,
) -> Result<Option<ScheduleIntentRecurrence>> {
    let Some(kind) = row.get::<Option<String>, _>("recurrence_kind") else {
        return Ok(None);
    };
    if kind.trim().is_empty() {
        return Ok(None);
    }
    let hour = row
        .get::<Option<i64>, _>("recurrence_hour")
        .map(|value| value as u8);
    let minute = row
        .get::<Option<i64>, _>("recurrence_minute")
        .map(|value| value as u8);
    match kind.as_str() {
        "DAILY" => Ok(Some(ScheduleIntentRecurrence::Daily {
            hour: hour.ok_or_else(|| anyhow!("daily recurrence hour missing"))?,
            minute: minute.ok_or_else(|| anyhow!("daily recurrence minute missing"))?,
        })),
        "WEEKLY" => Ok(Some(ScheduleIntentRecurrence::Weekly {
            weekday: row
                .get::<Option<i64>, _>("recurrence_weekday")
                .ok_or_else(|| anyhow!("weekly recurrence weekday missing"))?
                as u8,
            hour: hour.ok_or_else(|| anyhow!("weekly recurrence hour missing"))?,
            minute: minute.ok_or_else(|| anyhow!("weekly recurrence minute missing"))?,
        })),
        "MONTHLY" => Ok(Some(ScheduleIntentRecurrence::Monthly {
            day_of_month: row
                .get::<Option<i64>, _>("recurrence_day_of_month")
                .ok_or_else(|| anyhow!("monthly recurrence day missing"))?
                as u8,
            hour: hour.ok_or_else(|| anyhow!("monthly recurrence hour missing"))?,
            minute: minute.ok_or_else(|| anyhow!("monthly recurrence minute missing"))?,
        })),
        "CRON" => Ok(Some(ScheduleIntentRecurrence::Cron {
            expression: row
                .get::<Option<String>, _>("recurrence_cron")
                .unwrap_or_default(),
        })),
        value => Err(anyhow!("unknown watch recurrence kind: {value}")),
    }
}

fn parse_schedule_recurrence(row: &sqlx::sqlite::SqliteRow) -> Result<ScheduleIntentRecurrence> {
    let hour = row
        .get::<Option<i64>, _>("recurrence_hour")
        .map(|value| value as u8);
    let minute = row
        .get::<Option<i64>, _>("recurrence_minute")
        .map(|value| value as u8);
    match row.get::<&str, _>("recurrence_kind") {
        "DAILY" => Ok(ScheduleIntentRecurrence::Daily {
            hour: hour.ok_or_else(|| anyhow!("daily recurrence hour missing"))?,
            minute: minute.ok_or_else(|| anyhow!("daily recurrence minute missing"))?,
        }),
        "WEEKLY" => Ok(ScheduleIntentRecurrence::Weekly {
            weekday: row
                .get::<Option<i64>, _>("recurrence_weekday")
                .ok_or_else(|| anyhow!("weekly recurrence weekday missing"))?
                as u8,
            hour: hour.ok_or_else(|| anyhow!("weekly recurrence hour missing"))?,
            minute: minute.ok_or_else(|| anyhow!("weekly recurrence minute missing"))?,
        }),
        "MONTHLY" => Ok(ScheduleIntentRecurrence::Monthly {
            day_of_month: row
                .get::<Option<i64>, _>("recurrence_day_of_month")
                .ok_or_else(|| anyhow!("monthly recurrence day missing"))?
                as u8,
            hour: hour.ok_or_else(|| anyhow!("monthly recurrence hour missing"))?,
            minute: minute.ok_or_else(|| anyhow!("monthly recurrence minute missing"))?,
        }),
        "CRON" => Ok(ScheduleIntentRecurrence::Cron {
            expression: row.get("cron_expression"),
        }),
        value => Err(anyhow!("unknown schedule recurrence kind: {value}")),
    }
}

fn parse_schedule_target_action(value: &str) -> Result<ScheduleIntentTargetAction> {
    match value {
        "DRAFT_REPORT" => Ok(ScheduleIntentTargetAction::DraftReport),
        "DRAFT_FOLLOW_UP" => Ok(ScheduleIntentTargetAction::DraftFollowUp),
        "OBSERVE_ONLY" => Ok(ScheduleIntentTargetAction::ObserveOnly),
        "TOOL_AUDIT" => Ok(ScheduleIntentTargetAction::ToolAudit),
        _ => Err(anyhow!("unknown schedule target action: {value}")),
    }
}

fn parse_schedule_intent_state(value: &str) -> Result<ScheduleIntentState> {
    match value {
        "PENDING_REVIEW" => Ok(ScheduleIntentState::PendingReview),
        "REVIEW_NEEDED" => Ok(ScheduleIntentState::ReviewNeeded),
        "CLARIFICATION_NEEDED" => Ok(ScheduleIntentState::ClarificationNeeded),
        "APPROVED" => Ok(ScheduleIntentState::Approved),
        "CANCELED" => Ok(ScheduleIntentState::Canceled),
        "BLOCKED" => Ok(ScheduleIntentState::Blocked),
        _ => Err(anyhow!("unknown schedule intent state: {value}")),
    }
}

fn parse_schedule_intent_review_state(value: &str) -> Result<ScheduleIntentReviewState> {
    match value {
        "PENDING_REVIEW" => Ok(ScheduleIntentReviewState::PendingReview),
        "APPROVED" => Ok(ScheduleIntentReviewState::Approved),
        "REJECTED" => Ok(ScheduleIntentReviewState::Rejected),
        _ => Err(anyhow!("unknown schedule intent review state: {value}")),
    }
}

fn parse_scheduler_gate_policy(value: &str) -> Result<SchedulerGatePolicy> {
    match value {
        "AGGRESSIVE" => Ok(SchedulerGatePolicy::Aggressive),
        "NORMAL" => Ok(SchedulerGatePolicy::Normal),
        "THROTTLED" => Ok(SchedulerGatePolicy::Throttled),
        "PAUSED" => Ok(SchedulerGatePolicy::Paused),
        _ => Err(anyhow!("unknown scheduler gate policy: {value}")),
    }
}

fn parse_scheduler_gate_reason(value: &str) -> Result<SchedulerGateReason> {
    match value {
        "USER_DISABLED" => Ok(SchedulerGateReason::UserDisabled),
        "SIGNED_OUT" => Ok(SchedulerGateReason::SignedOut),
        "HOST_PRESSURE" => Ok(SchedulerGateReason::HostPressure),
        "UNKNOWN" => Ok(SchedulerGateReason::Unknown),
        _ => Err(anyhow!("unknown scheduler gate reason: {value}")),
    }
}

pub(super) async fn apply_expired_scheduled_automation_recovery(
    connection: &mut sqlx::SqliteConnection,
    id: &str,
    expected_state: SchedulerExecutionState,
    decision: zen_agent_domain::ExpiredLeaseRecoveryDecision,
    now: OffsetDateTime,
) -> Result<bool> {
    let lease_now = format_lease_timestamp(now)?;
    let now = format_timestamp(now)?;
    let result = match decision {
        zen_agent_domain::ExpiredLeaseRecoveryDecision::RetryScheduled { reason } => {
            sqlx::query(
                r#"
            UPDATE scheduled_automation_runs
            SET execution_state = 'RETRY_SCHEDULED', action_state = 'RESERVED',
                next_attempt_at = ?2, last_error_code = 'scheduler.lease.expired',
                sanitized_error = 'scheduled automation lease expired before effect',
                failure_class = 'LEASE_LOST',
                recovery_note = ?3,
                claimed_by = NULL, lease_expires_at = NULL,
                last_heartbeat_at = NULL, execution_timeout_at = NULL,
                updated_at = ?2
            WHERE scheduled_automation_run_id = ?1 AND execution_state = ?4
              AND (lease_expires_at <= ?5 OR execution_timeout_at <= ?5)
            "#,
            )
            .bind(id)
            .bind(&now)
            .bind(reason.as_str())
            .bind(expected_state.as_str())
            .bind(&lease_now)
            .execute(&mut *connection)
            .await?
        }
        zen_agent_domain::ExpiredLeaseRecoveryDecision::DeadLettered { reason } => {
            sqlx::query(
                r#"
            UPDATE scheduled_automation_runs
            SET execution_state = 'DEAD_LETTERED', next_attempt_at = NULL,
                last_error_code = 'scheduler.lease.expired',
                sanitized_error = 'scheduled automation lease expired before effect',
                failure_class = 'LEASE_LOST',
                recovery_note = ?3,
                dead_lettered_at = ?2, claimed_by = NULL, lease_expires_at = NULL,
                last_heartbeat_at = NULL, execution_timeout_at = NULL,
                updated_at = ?2
            WHERE scheduled_automation_run_id = ?1 AND execution_state = ?4
              AND (lease_expires_at <= ?5 OR execution_timeout_at <= ?5)
            "#,
            )
            .bind(id)
            .bind(&now)
            .bind(reason.as_str())
            .bind(expected_state.as_str())
            .bind(&lease_now)
            .execute(&mut *connection)
            .await?
        }
        zen_agent_domain::ExpiredLeaseRecoveryDecision::RecoveryRequired { reason } => {
            sqlx::query(
                r#"
            UPDATE scheduled_automation_runs
            SET execution_state = 'RECOVERY_REQUIRED', action_state = 'OUTCOME_UNKNOWN',
                next_attempt_at = NULL,
                last_error_code = 'scheduler.execution.outcome_unknown',
                sanitized_error = 'scheduled automation outcome is unknown after lease expiry',
                failure_class = 'OUTCOME_UNKNOWN', recovery_note = ?3,
                claimed_by = NULL, lease_expires_at = NULL,
                last_heartbeat_at = NULL, execution_timeout_at = NULL,
                updated_at = ?2
            WHERE scheduled_automation_run_id = ?1 AND execution_state = ?4
              AND (lease_expires_at <= ?5 OR execution_timeout_at <= ?5)
            "#,
            )
            .bind(id)
            .bind(&now)
            .bind(reason.as_str())
            .bind(expected_state.as_str())
            .bind(&lease_now)
            .execute(&mut *connection)
            .await?
        }
        zen_agent_domain::ExpiredLeaseRecoveryDecision::NotRecoverable => return Ok(false),
    };
    Ok(result.rows_affected() == 1)
}

pub(super) fn scheduled_automation_recovery_decision(
    execution_state: SchedulerExecutionState,
    action_state: &str,
    kind: &str,
    attempt_count: u32,
    max_attempts: u32,
) -> zen_agent_domain::ExpiredLeaseRecoveryDecision {
    use zen_agent_domain::{
        evaluate_expired_lease_recovery, ExpiredLeaseRecoveryInput, SchedulerEffectIdempotency,
    };
    let execution_state =
        if execution_state == SchedulerExecutionState::Claimed && action_state != "RESERVED" {
            SchedulerExecutionState::Executing
        } else {
            execution_state
        };
    let effect_idempotency = if kind == "SCOPED_TOOL_EXECUTION" {
        SchedulerEffectIdempotency::UnknownOrNonIdempotent
    } else {
        SchedulerEffectIdempotency::IdempotentOutcomeUnknown
    };
    evaluate_expired_lease_recovery(ExpiredLeaseRecoveryInput {
        execution_state,
        attempt_count,
        max_attempts,
        effect_idempotency,
    })
}
