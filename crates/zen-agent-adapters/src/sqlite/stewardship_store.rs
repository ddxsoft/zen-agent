use anyhow::{anyhow, Result};
use async_trait::async_trait;
use sqlx::Row;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    FollowUpTask, FollowUpTaskId, FollowUpTaskState, GoalMemoryLink, GoalMemoryLinkId,
    GoalMemoryLinkKind, SessionId, StewardshipGoal, StewardshipGoalId, StewardshipGoalState,
    TaskId, WatchTrigger, WatchTriggerId, WatchTriggerKind, WatchTriggerState,
};
use zen_agent_ports::StewardshipStorePort;

use super::{
    session_store::{format_timestamp, parse_timestamp},
    SqliteRuntimeStateStore,
};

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
        sqlx::query(
            r#"
            INSERT INTO watch_triggers (
                watch_trigger_id, goal_id, follow_up_task_id, kind, state, due_at,
                channel_adapter_id, external_thread_id, task_id, fire_reason,
                cancel_reason, created_at, updated_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
            ON CONFLICT(watch_trigger_id) DO UPDATE SET
                goal_id = excluded.goal_id,
                follow_up_task_id = excluded.follow_up_task_id,
                kind = excluded.kind,
                state = excluded.state,
                due_at = excluded.due_at,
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
                   channel_adapter_id, external_thread_id, task_id, fire_reason,
                   cancel_reason, created_at, updated_at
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
                   channel_adapter_id, external_thread_id, task_id, fire_reason,
                   cancel_reason, created_at, updated_at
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
                   channel_adapter_id, external_thread_id, task_id, fire_reason,
                   cancel_reason, created_at, updated_at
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
                   channel_adapter_id, external_thread_id, task_id, fire_reason,
                   cancel_reason, created_at, updated_at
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
                   channel_adapter_id, external_thread_id, task_id, fire_reason,
                   cancel_reason, created_at, updated_at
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
        _ => Err(anyhow!("unknown goal memory link kind: {value}")),
    }
}
