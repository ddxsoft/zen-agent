use anyhow::Result;
use sqlx::SqlitePool;

use super::schema::ensure_column;

pub(super) async fn apply(pool: &SqlitePool) -> Result<()> {
    ensure_column(
        pool,
        "sessions",
        "session_kind",
        "TEXT NOT NULL DEFAULT 'user'",
    )
    .await?;
    for (column, definition) in [
        ("claimed_by", "TEXT"),
        ("lease_generation", "INTEGER NOT NULL DEFAULT 0"),
        ("lease_until_us", "INTEGER"),
        ("attempt_count", "INTEGER NOT NULL DEFAULT 0"),
        ("subagent_preset", "TEXT"),
        ("delegation_stopped_at_us", "INTEGER"),
    ] {
        ensure_column(pool, "tasks", column, definition).await?;
    }
    for (column, definition) in [
        ("request_key", "TEXT"),
        ("expires_at_us", "INTEGER"),
        ("decision_reason_code", "TEXT"),
        ("execution_json", "TEXT"),
    ] {
        ensure_column(pool, "delegated_task_plans", column, definition).await?;
    }
    sqlx::raw_sql(
        r#"
        CREATE INDEX IF NOT EXISTS idx_tasks_lease_expiry ON tasks(lease_until_us)
            WHERE lifecycle_state IN ('QUEUED','PLANNED','EXECUTING','WAITING_TOOL');
        CREATE INDEX IF NOT EXISTS idx_sessions_owner_kind ON sessions(owner_id, session_kind);
        CREATE UNIQUE INDEX IF NOT EXISTS idx_delegated_task_plans_parent_request
            ON delegated_task_plans(parent_task_id, request_key) WHERE request_key IS NOT NULL;

        CREATE VIEW IF NOT EXISTS active_subagent_parents AS
        SELECT t.task_id, t.turn_id, t.workspace_id, s.session_id, s.owner_id, s.project_id,
               s.repository_binding_id, s.repository_binding_version, s.base_sha, s.head_branch,
               s.authorization_root, s.working_directory
          FROM tasks t JOIN sessions s ON s.session_id = t.session_id
         WHERE t.subagent_preset = 'readonly' AND t.delegation_stopped_at_us IS NULL
           AND t.lifecycle_state IN ('EXECUTING','WAITING_TOOL')
           AND t.workspace_id = s.workspace_id
           AND s.session_kind = 'user' AND s.lifecycle_state = 'IDLE' AND s.governance_stop_required = 0
           AND (s.owner_id = '00000000-0000-0000-0000-000000000000' OR (
                EXISTS (SELECT 1 FROM team_users u WHERE u.user_id = s.owner_id AND u.enabled = 1)
                AND (s.project_id IS NULL OR EXISTS (
                    SELECT 1 FROM team_projects p JOIN team_project_members m USING(project_id)
                    WHERE p.project_id = s.project_id AND m.user_id = s.owner_id AND p.enabled = 1
                ))
           ));

        CREATE TABLE IF NOT EXISTS subagent_runs (
            child_task_id TEXT PRIMARY KEY REFERENCES tasks(task_id),
            parent_task_id TEXT NOT NULL REFERENCES tasks(task_id),
            root_task_id TEXT NOT NULL REFERENCES tasks(task_id),
            parent_session_id TEXT NOT NULL REFERENCES sessions(session_id),
            child_session_id TEXT NOT NULL UNIQUE REFERENCES sessions(session_id),
            workspace_id TEXT NOT NULL,
            owner_id TEXT NOT NULL,
            project_id TEXT,
            preset TEXT NOT NULL CHECK(preset IN ('readonly','web_research','legacy')),
            state TEXT NOT NULL CHECK(state IN ('QUEUED','RUNNING','CANCELLING',
                                               'COMPLETED','FAILED','CANCELED','UNKNOWN')),
            state_reason TEXT,
            revision INTEGER NOT NULL DEFAULT 0 CHECK(revision >= 0),
            model_route_json TEXT NOT NULL,
            policy_digest TEXT NOT NULL,
            request_key TEXT NOT NULL,
            lease_generation INTEGER NOT NULL DEFAULT 0,
            deadline_us INTEGER NOT NULL,
            result_ref TEXT,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            UNIQUE(parent_task_id, request_key)
        );
        CREATE INDEX IF NOT EXISTS idx_subagent_runs_parent_state
            ON subagent_runs(parent_task_id, state, created_at);

        CREATE TABLE IF NOT EXISTS subagent_results (
            child_task_id TEXT PRIMARY KEY REFERENCES subagent_runs(child_task_id),
            parent_task_id TEXT NOT NULL REFERENCES tasks(task_id),
            summary TEXT NOT NULL,
            summary_digest TEXT NOT NULL,
            body_json TEXT NOT NULL,
            body_bytes INTEGER NOT NULL CHECK(body_bytes BETWEEN 0 AND 65536),
            body_digest TEXT NOT NULL,
            result_ref TEXT NOT NULL UNIQUE,
            sources_json TEXT NOT NULL,
            gaps_json TEXT NOT NULL,
            created_at TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS subagent_budget_reservations (
            reservation_id TEXT PRIMARY KEY,
            root_task_id TEXT NOT NULL REFERENCES tasks(task_id),
            child_task_id TEXT REFERENCES subagent_runs(child_task_id),
            dimension TEXT NOT NULL,
            reserved INTEGER NOT NULL CHECK(reserved >= 0),
            consumed INTEGER NOT NULL DEFAULT 0 CHECK(consumed BETWEEN 0 AND reserved),
            state TEXT NOT NULL CHECK(state IN ('RESERVED','COMMITTED','RELEASED')),
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );
        CREATE UNIQUE INDEX IF NOT EXISTS idx_subagent_budget_child_dimension
            ON subagent_budget_reservations(root_task_id, child_task_id, dimension)
            WHERE child_task_id IS NOT NULL;
        CREATE UNIQUE INDEX IF NOT EXISTS idx_subagent_budget_root_dimension
            ON subagent_budget_reservations(root_task_id, dimension) WHERE child_task_id IS NULL;
        "#,
    )
    .execute(pool)
    .await?;
    Ok(())
}
