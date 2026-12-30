use anyhow::Result;
use sqlx::{Row, SqlitePool};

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
    sqlx::Executor::execute(pool, sqlx::raw_sql(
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
    ))
    .await?;
    apply_research_schema(pool).await?;
    Ok(())
}


/// New research-only authority is additive. Migrate within a write transaction;
/// no legacy readonly row is granted an active research root.
async fn apply_research_schema(pool: &SqlitePool) -> Result<()> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::Executor::execute(&mut *tx, sqlx::raw_sql(r#"
CREATE TABLE IF NOT EXISTS delegation_roots (
    root_task_id TEXT PRIMARY KEY REFERENCES tasks(task_id),
    session_id TEXT NOT NULL REFERENCES sessions(session_id),
    owner_id TEXT NOT NULL,
    project_id TEXT,
    workspace_id TEXT NOT NULL,
    state TEXT NOT NULL CHECK(state IN ('OPEN','SEALED','MERGING','CLOSED')),
    policy_digest TEXT NOT NULL,
    web_config_digest TEXT NOT NULL,
    research_digest TEXT NOT NULL,
    deadline_us INTEGER NOT NULL,
    merge_task_id TEXT REFERENCES tasks(task_id),
    close_reason TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS delegated_research_credentials (
    credential_id TEXT PRIMARY KEY,
    root_task_id TEXT NOT NULL REFERENCES delegation_roots(root_task_id),
    child_task_id TEXT NOT NULL UNIQUE REFERENCES subagent_runs(child_task_id),
    plan_id TEXT NOT NULL UNIQUE REFERENCES delegated_task_plans(plan_id),
    workspace_id TEXT NOT NULL,
    owner_id TEXT NOT NULL,
    project_id TEXT,
    state TEXT NOT NULL CHECK(state IN ('ACTIVE','REVOKED','EXPIRED')),
    issued_at_us INTEGER NOT NULL,
    expires_at_us INTEGER NOT NULL CHECK(expires_at_us > issued_at_us),
    policy_digest TEXT NOT NULL,
    web_config_digest TEXT NOT NULL,
    scope_digest TEXT NOT NULL,
    include_domains_json TEXT NOT NULL,
    exclude_domains_json TEXT NOT NULL,
    allow_advanced INTEGER NOT NULL DEFAULT 0 CHECK(allow_advanced IN (0,1)),
    revoked_at_us INTEGER,
    revoke_reason TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS research_parent_evidence (
    parent_task_id TEXT NOT NULL REFERENCES tasks(task_id),
    root_task_id TEXT NOT NULL REFERENCES delegation_roots(root_task_id),
    evidence_id TEXT NOT NULL,
    child_task_id TEXT NOT NULL REFERENCES subagent_runs(child_task_id),
    child_generation INTEGER NOT NULL CHECK(child_generation > 0),
    result_ref TEXT NOT NULL,
    reference_json TEXT NOT NULL,
    registered_at TEXT NOT NULL,
    PRIMARY KEY (parent_task_id, evidence_id)
);

CREATE TABLE IF NOT EXISTS subagent_resume_requests (
    resume_id TEXT PRIMARY KEY,
    root_task_id TEXT NOT NULL UNIQUE REFERENCES delegation_roots(root_task_id),
    session_id TEXT NOT NULL REFERENCES sessions(session_id),
    resume_task_id TEXT UNIQUE REFERENCES tasks(task_id),
    state TEXT NOT NULL CHECK(state IN ('PENDING','STARTED','COMPLETED','FAILED','CANCELED')),
    lease_generation INTEGER NOT NULL DEFAULT 0 CHECK(lease_generation >= 0),
    lease_until_us INTEGER,
    attempts INTEGER NOT NULL DEFAULT 0 CHECK(attempts BETWEEN 0 AND 3),
    next_attempt_us INTEGER NOT NULL,
    reason TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_research_roots_state_deadline
    ON delegation_roots(state, deadline_us);
CREATE INDEX IF NOT EXISTS idx_research_credential_root_state
    ON delegated_research_credentials(root_task_id, state, expires_at_us);
CREATE INDEX IF NOT EXISTS idx_resume_requests_due
    ON subagent_resume_requests(state, next_attempt_us);
CREATE INDEX IF NOT EXISTS idx_parent_evidence_child
    ON research_parent_evidence(child_task_id, child_generation);
    "#)).await?;
    for (table, column, definition) in [
        ("research_runs", "root_task_id", "TEXT"),
        ("research_runs", "parent_task_id", "TEXT"),
        ("research_runs", "credential_id", "TEXT"),
        ("tasks", "resumed_from_task_id", "TEXT"),
        ("delegated_task_plans", "credential_id", "TEXT"),
        ("subagent_results", "evidence_json", "TEXT NOT NULL DEFAULT '[]'"),
        ("subagent_results", "sealed_generation", "INTEGER NOT NULL DEFAULT 0"),
        ("research_parent_evidence", "result_tool_call_id", "TEXT NOT NULL DEFAULT ''"),
        ("subagent_resume_requests", "worker_id", "TEXT"),
        ("delegation_roots", "model_profile_id", "TEXT"),
    ] {
        let rows = sqlx::query(&format!("PRAGMA table_info({table})"))
            .fetch_all(&mut *tx).await?;
        if !rows.iter().any(|row| row.get::<&str, _>("name") == column) {
            sqlx::query(&format!("ALTER TABLE {table} ADD COLUMN {column} {definition}"))
                .execute(&mut *tx).await?;
        }
    }
    // Unlike the readonly view, the research authority is durable after a
    // normal foreground exit. Scope and current team membership remain mandatory.
    sqlx::Executor::execute(&mut *tx, sqlx::raw_sql(r#"
        CREATE VIEW IF NOT EXISTS authorized_research_roots AS
        SELECT r.*
          FROM delegation_roots r
          JOIN tasks t ON t.task_id=r.root_task_id AND t.session_id=r.session_id
             AND t.workspace_id=r.workspace_id AND t.owner_id=r.owner_id
             AND t.project_id IS r.project_id AND t.subagent_preset='web_research'
             AND t.delegation_stopped_at_us IS NULL
          JOIN sessions s ON s.session_id=r.session_id AND s.owner_id=r.owner_id
             AND s.project_id IS r.project_id AND s.workspace_id=r.workspace_id
             AND s.session_kind='user' AND s.lifecycle_state='IDLE'
             AND s.governance_stop_required=0
         WHERE r.state IN ('OPEN','SEALED','MERGING')
           AND (r.owner_id='00000000-0000-0000-0000-000000000000' OR (
                EXISTS (SELECT 1 FROM team_users u WHERE u.user_id=r.owner_id AND u.enabled=1)
                AND (r.project_id IS NULL OR EXISTS (
                    SELECT 1 FROM team_projects p JOIN team_project_members m USING(project_id)
                     WHERE p.project_id=r.project_id AND m.user_id=r.owner_id AND p.enabled=1
                ))
           ));
        DROP VIEW IF EXISTS authorized_research_children;
        CREATE VIEW authorized_research_children AS
        SELECT c.child_task_id, c.credential_id, MIN(c.expires_at_us, root.deadline_us, r.deadline_us) AS deadline_us
          FROM delegated_research_credentials c
          JOIN subagent_runs r ON r.child_task_id=c.child_task_id
             AND r.root_task_id=c.root_task_id AND r.parent_task_id=c.root_task_id
             AND r.owner_id=c.owner_id AND r.project_id IS c.project_id
             AND r.workspace_id=c.workspace_id AND r.policy_digest=c.policy_digest
             AND r.preset='web_research'
          JOIN authorized_research_roots root ON root.root_task_id=c.root_task_id
             AND root.owner_id=c.owner_id AND root.project_id IS c.project_id
             AND root.workspace_id=c.workspace_id AND root.policy_digest=c.policy_digest
             AND root.web_config_digest=c.web_config_digest AND root.session_id=r.parent_session_id
             AND root.state IN ('OPEN','SEALED')
          JOIN delegated_task_plans plan ON plan.plan_id=c.plan_id
             AND plan.credential_id=c.credential_id AND plan.state='approved'
             AND plan.parent_task_id=r.parent_task_id AND plan.child_task_id=r.child_task_id
             AND plan.request_key=r.request_key
          JOIN task_graph_edges e ON e.parent_task_id=r.parent_task_id AND e.child_task_id=r.child_task_id
             AND e.relationship_kind='delegated_subtask'
          JOIN sessions s ON s.session_id=r.child_session_id AND s.owner_id=c.owner_id
             AND s.workspace_id=c.workspace_id AND s.project_id IS c.project_id
             AND s.session_kind='subagent' AND s.lifecycle_state='IDLE'
             AND s.governance_stop_required=0
         WHERE c.state='ACTIVE';

        DROP VIEW IF EXISTS ready_research_merges;
        CREATE VIEW ready_research_merges AS
        SELECT r.root_task_id, r.session_id, r.deadline_us
          FROM authorized_research_roots r
         WHERE r.state = 'SEALED'
           AND EXISTS (SELECT 1 FROM subagent_runs c WHERE c.root_task_id = r.root_task_id
                       AND c.parent_task_id = r.root_task_id AND c.preset = 'web_research')
           AND NOT EXISTS (SELECT 1 FROM subagent_runs c WHERE c.root_task_id = r.root_task_id
                           AND c.state IN ('QUEUED', 'RUNNING', 'CANCELLING'))
           AND NOT EXISTS (SELECT 1 FROM delegated_task_plans p WHERE p.parent_task_id = r.root_task_id
                           AND p.request_key IS NOT NULL AND p.state = 'drafted');
    "#)).await?;
    tx.commit().await?;
    Ok(())
}
