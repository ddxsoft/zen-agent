use anyhow::{anyhow, Result};
use async_trait::async_trait;
use sqlx::Row;
use uuid::Uuid;
use zen_agent_domain::{SessionId, TaskId, TaskLifecycleState, TaskRecord};
use zen_agent_ports::TaskStorePort;

use super::session_store::{format_timestamp, parse_timestamp};
use super::SqliteRuntimeStateStore;

#[async_trait]
impl TaskStorePort for SqliteRuntimeStateStore {
    async fn get_task_for_owner(
        &self,
        owner: &zen_agent_domain::UserId,
        task: &TaskId,
    ) -> Result<Option<TaskRecord>> {
        let row = sqlx::query("SELECT t.task_id,t.session_id,COALESCE(t.turn_id,'') AS turn_id,t.workspace_id,t.input_text,t.lifecycle_state,t.created_at,t.updated_at FROM tasks t JOIN sessions s ON s.session_id=t.session_id WHERE s.owner_id=?1 AND s.session_kind='user' AND EXISTS (SELECT 1 FROM team_users u WHERE u.user_id=s.owner_id AND u.enabled=1 AND u.user_id!='00000000-0000-0000-0000-000000000000') AND (s.project_id IS NULL OR EXISTS (SELECT 1 FROM team_projects p JOIN team_project_members m ON m.project_id=p.project_id WHERE p.project_id=s.project_id AND p.enabled=1 AND m.user_id=s.owner_id)) AND t.task_id=?2")
            .bind(owner.0.to_string()).bind(task.0.to_string()).fetch_optional(&self.read_pool).await?;
        row.map(map_task_row).transpose()
    }
    async fn list_tasks_for_owner(
        &self,
        owner: &zen_agent_domain::UserId,
        limit: usize,
    ) -> Result<Vec<TaskRecord>> {
        let rows = sqlx::query("SELECT t.task_id,t.session_id,COALESCE(t.turn_id,'') AS turn_id,t.workspace_id,t.input_text,t.lifecycle_state,t.created_at,t.updated_at FROM tasks t JOIN sessions s ON s.session_id=t.session_id WHERE s.owner_id=?1 AND s.session_kind='user' AND EXISTS (SELECT 1 FROM team_users u WHERE u.user_id=s.owner_id AND u.enabled=1 AND u.user_id!='00000000-0000-0000-0000-000000000000') AND (s.project_id IS NULL OR EXISTS (SELECT 1 FROM team_projects p JOIN team_project_members m ON m.project_id=p.project_id WHERE p.project_id=s.project_id AND p.enabled=1 AND m.user_id=s.owner_id)) ORDER BY t.created_at DESC,t.task_id DESC LIMIT ?2")
            .bind(owner.0.to_string()).bind(limit.clamp(1,100) as i64).fetch_all(&self.read_pool).await?;
        rows.into_iter().map(map_task_row).collect()
    }
    async fn list_session_tasks_for_owner(
        &self,
        owner: &zen_agent_domain::UserId,
        session_id: &SessionId,
        limit: usize,
    ) -> Result<Vec<TaskRecord>> {
        let rows = sqlx::query("SELECT t.task_id,t.session_id,COALESCE(t.turn_id,'') AS turn_id,t.workspace_id,t.input_text,t.lifecycle_state,t.created_at,t.updated_at FROM tasks t JOIN sessions s ON s.session_id=t.session_id WHERE s.owner_id=?1 AND s.session_kind='user' AND s.governance_stop_required=0 AND EXISTS (SELECT 1 FROM team_users u WHERE u.user_id=s.owner_id AND u.enabled=1 AND u.user_id!='00000000-0000-0000-0000-000000000000') AND (s.project_id IS NULL OR EXISTS (SELECT 1 FROM team_projects p JOIN team_project_members m ON m.project_id=p.project_id WHERE p.project_id=s.project_id AND p.enabled=1 AND m.user_id=s.owner_id)) AND t.session_id=?2 ORDER BY t.created_at DESC,t.task_id DESC LIMIT ?3")
            .bind(owner.0.to_string()).bind(session_id.0.to_string()).bind(limit.clamp(1,100) as i64).fetch_all(&self.read_pool).await?;
        rows.into_iter().map(map_task_row).collect()
    }

    async fn update_task_for_owner(
        &self,
        owner: &zen_agent_domain::UserId,
        task: TaskRecord,
    ) -> Result<TaskRecord> {
        let changed = sqlx::query("UPDATE tasks SET workspace_id=?1,input_text=?2,lifecycle_state=?3,updated_at=?4 WHERE task_id=?5 AND session_id=?6 AND EXISTS (SELECT 1 FROM sessions s JOIN team_users u ON u.user_id=s.owner_id WHERE s.session_id=tasks.session_id AND s.owner_id=?7 AND s.session_kind='user' AND u.enabled=1 AND s.owner_id!='00000000-0000-0000-0000-000000000000' AND (s.project_id IS NULL OR EXISTS (SELECT 1 FROM team_projects p JOIN team_project_members m ON m.project_id=p.project_id WHERE p.project_id=s.project_id AND p.enabled=1 AND m.user_id=s.owner_id)))")
            .bind(&task.workspace_id).bind(&task.input_text).bind(task.lifecycle_state.as_str()).bind(format_timestamp(task.updated_at)?).bind(task.task_id.0.to_string()).bind(task.session_id.0.to_string()).bind(owner.0.to_string()).execute(&self.pool).await?.rows_affected();
        anyhow::ensure!(changed == 1, "team.resource.not_found");
        Ok(task)
    }

    async fn create_task(&self, task: TaskRecord) -> Result<TaskRecord> {
        self.create_prompt_task_with_preset(task, None).await
    }

    async fn create_prompt_task_with_preset(
        &self,
        task: TaskRecord,
        preset: Option<zen_agent_domain::SubagentPreset>,
    ) -> Result<TaskRecord> {
        use zen_agent_domain::SubagentPreset;
        let preset = match preset {
            Some(SubagentPreset::Readonly) => Some("readonly"),
            Some(SubagentPreset::WebResearch) => Some("web_research"),
            None => None,
            _ => anyhow::bail!("subagent.invalid_preset"),
        };
        let inserted = sqlx::query(
            r#"
            INSERT INTO tasks (
                task_id,
                session_id,
                turn_id,
                workspace_id,
                input_text,
                lifecycle_state,
                created_at,
                updated_at,
                subagent_preset
            )
            SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9
            WHERE NOT EXISTS (
                SELECT 1 FROM interaction_session_reservations WHERE session_id = ?2
            ) AND (?9 IS NULL OR EXISTS(
                SELECT 1 FROM sessions WHERE session_id = ?2 AND session_kind = 'user'
                   AND workspace_id = ?4 AND lifecycle_state = 'IDLE' AND governance_stop_required = 0
            ))
            "#,
        )
        .bind(task.task_id.0.to_string())
        .bind(task.session_id.0.to_string())
        .bind(task.turn_id.clone())
        .bind(task.workspace_id.clone())
        .bind(task.input_text.clone())
        .bind(task.lifecycle_state.as_str())
        .bind(format_timestamp(task.created_at)?)
        .bind(format_timestamp(task.updated_at)?)
        .bind(preset)
        .execute(&self.pool)
        .await?
        .rows_affected();
        anyhow::ensure!(inserted == 1, "turn.session_busy");

        Ok(task)
    }

    async fn get_task(&self, task_id: &TaskId) -> Result<Option<TaskRecord>> {
        let row = sqlx::query(
            r#"
            SELECT task_id, session_id, COALESCE(turn_id, '') AS turn_id, workspace_id, input_text, lifecycle_state, created_at, updated_at
            FROM tasks
            WHERE task_id = ?1
            "#,
        )
        .bind(task_id.0.to_string())
        .fetch_optional(&self.read_pool)
        .await?;

        row.map(map_task_row).transpose()
    }

    async fn get_local_task_for_diagnostics(&self, id: &TaskId) -> Result<Option<TaskRecord>> {
        let row = sqlx::query(
            "SELECT t.task_id, t.session_id, COALESCE(t.turn_id, '') AS turn_id,
                    t.workspace_id, '[redacted]' AS input_text, t.lifecycle_state,
                    t.created_at, t.updated_at
               FROM tasks t JOIN sessions s ON s.session_id = t.session_id
              WHERE t.task_id = ?1 AND s.owner_id = ?2
                AND s.project_id IS NULL AND s.session_kind = 'user'",
        )
        .bind(id.0.to_string())
        .bind(zen_agent_domain::UserId::local_single_user().0.to_string())
        .fetch_optional(&self.read_pool)
        .await?;
        row.map(map_task_row).transpose()
    }

    async fn get_task_for_turn(
        &self,
        session_id: &SessionId,
        turn_id: &str,
    ) -> Result<Option<TaskRecord>> {
        let row = sqlx::query(
            r#"
            SELECT task_id, session_id, COALESCE(turn_id, '') AS turn_id, workspace_id, input_text, lifecycle_state, created_at, updated_at
            FROM tasks
            WHERE session_id = ?1 AND turn_id = ?2
            "#,
        )
        .bind(session_id.0.to_string())
        .bind(turn_id)
        .fetch_optional(&self.read_pool)
        .await?;

        row.map(map_task_row).transpose()
    }

    async fn update_task(&self, task: TaskRecord) -> Result<TaskRecord> {
        sqlx::query(
            r#"
            UPDATE tasks
            SET workspace_id = ?2,
                input_text = ?3,
                lifecycle_state = ?4,
                updated_at = ?5
            WHERE task_id = ?1
            "#,
        )
        .bind(task.task_id.0.to_string())
        .bind(task.workspace_id.clone())
        .bind(task.input_text.clone())
        .bind(task.lifecycle_state.as_str())
        .bind(format_timestamp(task.updated_at)?)
        .execute(&self.pool)
        .await?;

        Ok(task)
    }

    async fn list_tasks(&self) -> Result<Vec<TaskRecord>> {
        let rows = sqlx::query(
            r#"
            SELECT task_id, session_id, COALESCE(turn_id, '') AS turn_id, workspace_id, input_text, lifecycle_state, created_at, updated_at
            FROM tasks
            WHERE EXISTS (SELECT 1 FROM sessions s WHERE s.session_id=tasks.session_id AND s.session_kind='user')
            ORDER BY created_at DESC, task_id DESC
            "#,
        )
        .fetch_all(&self.read_pool)
        .await?;

        rows.into_iter().map(map_task_row).collect()
    }

    async fn list_session_tasks(&self, session_id: &SessionId) -> Result<Vec<TaskRecord>> {
        let rows = sqlx::query(
            r#"
            SELECT task_id, session_id, COALESCE(turn_id, '') AS turn_id, workspace_id, input_text, lifecycle_state, created_at, updated_at
            FROM tasks
            WHERE session_id = ?1
            ORDER BY created_at ASC, task_id ASC
            "#,
        )
        .bind(session_id.0.to_string())
        .fetch_all(&self.read_pool)
        .await?;

        rows.into_iter().map(map_task_row).collect()
    }

    async fn get_latest_task_for_session(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<TaskRecord>> {
        let row = sqlx::query(
            r#"
            SELECT task_id, session_id, COALESCE(turn_id, '') AS turn_id, workspace_id, input_text, lifecycle_state, created_at, updated_at
            FROM tasks
            WHERE session_id = ?1
              AND NOT (
                  COALESCE(turn_id, '') = ''
                  AND instr(input_text, 'memory archivist ') = 1
                  AND EXISTS (
                      SELECT 1 FROM background_jobs b
                      WHERE b.task_id=tasks.task_id AND b.session_id=tasks.session_id
                        AND b.job_type IN ('memory_deposition.threshold_check', 'memory_deposition.archivist')
                  )
              )
            ORDER BY created_at DESC, task_id DESC
            LIMIT 1
            "#,
        )
        .bind(session_id.0.to_string())
        .fetch_optional(&self.read_pool)
        .await?;

        row.map(map_task_row).transpose()
    }

    async fn claim_queued_delegated_subtask(
        &self,
        task_id: Option<&TaskId>,
    ) -> Result<Option<TaskRecord>> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let candidate_id: Option<String> = sqlx::query_scalar(
            r#"
            SELECT t.task_id
            FROM tasks t
            JOIN task_graph_edges e ON e.child_task_id = t.task_id
            JOIN sessions s ON s.session_id = t.session_id
            WHERE t.lifecycle_state = 'QUEUED'
              AND e.relationship_kind = 'delegated_subtask'
              -- Only a missing preset defaults to legacy. An orphaned managed
              -- edge is still ineligible, even if its run row is absent.
              AND CASE WHEN json_valid(e.scope_json) THEN
                  json_type(e.scope_json) = 'object' AND (
                      json_type(e.scope_json, '$.preset') IS NULL
                      OR json_extract(e.scope_json, '$.preset') = 'legacy'
                  )
                  ELSE 0 END
              AND NOT EXISTS (SELECT 1 FROM subagent_runs r WHERE r.child_task_id = t.task_id)
              AND s.governance_stop_required = 0
              AND (?1 IS NULL OR t.task_id = ?1)
              AND (
                  s.owner_id = '00000000-0000-0000-0000-000000000000'
                  OR (
                      EXISTS (
                          SELECT 1 FROM team_users u
                          WHERE u.user_id = s.owner_id AND u.enabled = 1
                      )
                      AND (
                          s.project_id IS NULL
                          OR EXISTS (
                              SELECT 1 FROM team_projects p
                              JOIN team_project_members m ON m.project_id = p.project_id
                              WHERE p.project_id = s.project_id
                                AND p.enabled = 1
                                AND m.user_id = s.owner_id
                          )
                      )
                  )
              )
            ORDER BY t.created_at ASC, t.task_id ASC
            LIMIT 1
            "#,
        )
        .bind(task_id.map(|id| id.0.to_string()))
        .fetch_optional(&mut *tx)
        .await?;

        let Some(claimed_id) = candidate_id else {
            tx.commit().await?;
            return Ok(None);
        };
        let now = format_timestamp(time::OffsetDateTime::now_utc())?;
        let changed = sqlx::query(
            "UPDATE tasks SET lifecycle_state = 'EXECUTING', updated_at = ?2 WHERE task_id = ?1 AND lifecycle_state = 'QUEUED'",
        )
        .bind(&claimed_id)
        .bind(&now)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if changed != 1 {
            tx.commit().await?;
            return Ok(None);
        }
        let row = sqlx::query(
            "SELECT task_id, session_id, COALESCE(turn_id, '') AS turn_id, workspace_id, input_text, lifecycle_state, created_at, updated_at FROM tasks WHERE task_id = ?1",
        )
        .bind(&claimed_id)
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(Some(map_task_row(row)?))
    }
}

fn map_task_row(row: sqlx::sqlite::SqliteRow) -> Result<TaskRecord> {
    Ok(TaskRecord {
        task_id: TaskId(Uuid::parse_str(row.get::<&str, _>("task_id"))?),
        session_id: SessionId(Uuid::parse_str(row.get::<&str, _>("session_id"))?),
        turn_id: row.get("turn_id"),
        workspace_id: row.get("workspace_id"),
        input_text: row.get("input_text"),
        lifecycle_state: parse_task_lifecycle_state(row.get::<&str, _>("lifecycle_state"))?,
        created_at: parse_timestamp(row.get::<&str, _>("created_at"))?,
        updated_at: parse_timestamp(row.get::<&str, _>("updated_at"))?,
    })
}

pub(crate) fn parse_task_lifecycle_state(value: &str) -> Result<TaskLifecycleState> {
    match value {
        "QUEUED" => Ok(TaskLifecycleState::Queued),
        "PLANNED" => Ok(TaskLifecycleState::Planned),
        "EXECUTING" => Ok(TaskLifecycleState::Executing),
        "WAITING_TOOL" => Ok(TaskLifecycleState::WaitingTool),
        "WAITING_APPROVAL" => Ok(TaskLifecycleState::WaitingApproval),
        "WAITING_INTERACTION" => Ok(TaskLifecycleState::WaitingInteraction),
        "COMPLETED" => Ok(TaskLifecycleState::Completed),
        "FAILED" => Ok(TaskLifecycleState::Failed),
        "CANCELED" => Ok(TaskLifecycleState::Canceled),
        _ => Err(anyhow!("unknown task lifecycle_state: {value}")),
    }
}
