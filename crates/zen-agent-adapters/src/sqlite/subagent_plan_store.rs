use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{sqlite::SqliteRow, Row, SqliteConnection};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    DelegatedTaskPlanDecision, DelegatedTaskPlanId, DelegatedTaskPlanState, DelegatedTaskScope,
    DelegatedResearchScope, ResearchBudget, SubagentPreset, SubagentResourceLimit, TaskEventKind, TaskId,
    SUBAGENT_READONLY_TOOLS, SUBAGENT_WEB_RESEARCH_TOOLS,
};
use zen_agent_ports::{
    CreateDelegatedPlan, DelegatedExecutionLimits, DelegatedPlanReceipt, DelegationParent,
    ReviewDelegatedPlan,
};

use super::{session_store::format_timestamp, RuntimeEventNotice, SqliteRuntimeStateStore};

#[derive(Serialize, Deserialize)]
struct PlannedExecution {
    parent: DelegationParent,
    limits: DelegatedExecutionLimits,
    max_children: u32,
    #[serde(default)]
    research: Option<DelegatedResearchScope>,
}

fn research_scope_digest(plan: Uuid, scope: &DelegatedTaskScope, execution: &PlannedExecution) -> Result<String> {
    Ok(zen_agent_domain::domain_digest("delegated-research-scope",
        &serde_json::to_vec(&(plan, scope, execution))?)?.as_str().to_owned())
}

// This excerpt is persisted on the operator's session stream. Redact before
// shortening so a clipped credential cannot evade prefix or URL detection.
fn review_excerpt(text: &str) -> String {
    let (safe, _) = zen_agent_domain::redact_presigned_urls(text);
    let safe = zen_agent_domain::redact_metadata_text(&safe);
    let line = safe.split_whitespace()
        .map(|word| if word.contains("://") { "[URL]" } else { word })
        .collect::<Vec<_>>()
        .join(" ");
    let mut chars = line.chars().filter(|c| {
        !c.is_control() && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    });
    let mut excerpt: String = chars.by_ref().take(240).collect();
    if chars.next().is_some() {
        excerpt.push('…');
    }
    excerpt
}

pub(super) async fn verify_credential_binding(
    db: &mut SqliteConnection, lease: &zen_agent_ports::ChildLease,
    check: &zen_agent_ports::ResearchCredentialCheck,
) -> Result<DelegatedResearchScope> {
    let id = lease.credential_id.ok_or_else(|| anyhow::anyhow!("subagent.credential_required"))?;
    let row = sqlx::query("SELECT c.*,p.scope_json,p.execution_json FROM delegated_research_credentials c
        JOIN delegated_task_plans p ON p.plan_id=c.plan_id AND p.credential_id=c.credential_id
        JOIN subagent_runs r ON r.child_task_id=c.child_task_id
        WHERE c.credential_id=? AND c.child_task_id=? AND c.root_task_id=?
          AND c.owner_id=? AND c.project_id IS ? AND c.workspace_id=? AND r.child_session_id=?")
        .bind(id.to_string()).bind(lease.child_id.0.to_string()).bind(lease.parent_id.0.to_string())
        .bind(lease.owner_id.to_string()).bind(&lease.project_id).bind(&lease.scope.workspace_id)
        .bind(lease.session_id.0.to_string()).fetch_optional(db).await?
        .ok_or_else(|| anyhow::anyhow!("subagent.credential_required"))?;
    ensure!(row.get::<&str, _>("state") == "ACTIVE", "subagent.credential_revoked");
    ensure!(row.get::<i64, _>("expires_at_us") > epoch_us(check.now), "subagent.credential_expired");
    ensure!(row.get::<&str, _>("policy_digest") == check.policy_digest
        && lease.policy_digest == check.policy_digest
        && row.get::<&str, _>("web_config_digest") == check.web_config_digest,
        "subagent.research_scope_changed");
    let scope: DelegatedTaskScope = serde_json::from_str(row.get("scope_json"))?;
    let execution: PlannedExecution = serde_json::from_str(row.get("execution_json"))?;
    let binding = execution.research.as_ref().ok_or_else(|| anyhow::anyhow!("subagent.credential_required"))?;
    let expected = research_scope_digest(Uuid::parse_str(row.get("plan_id"))?,&scope,&execution)?;
    let mut edge_scope = scope;
    edge_scope.session_id = lease.session_id.clone();
    ensure!(edge_scope == lease.scope && expected == row.get::<&str, _>("scope_digest")
        && binding.web_config_digest == check.web_config_digest
        && execution.limits.policy_digest == check.policy_digest
        && serde_json::from_str::<Vec<String>>(row.get("include_domains_json"))? == binding.include_domains
        && serde_json::from_str::<Vec<String>>(row.get("exclude_domains_json"))? == binding.exclude_domains
        && !row.get::<bool, _>("allow_advanced") && !binding.allow_advanced,
        "subagent.research_scope_changed");
    ensure!(!check.advanced && check.domains.iter().all(|domain| binding.permits_domain(domain)),
        "subagent.research_domain_denied");
    Ok(binding.clone())
}

pub(super) fn epoch_us(value: OffsetDateTime) -> i64 {
    (value.unix_timestamp_nanos() / 1_000) as i64
}

pub(super) async fn notify_parent(store: &SqliteRuntimeStateStore, parent: TaskId) {
    let session: Result<Option<String>, sqlx::Error> =
        sqlx::query_scalar("SELECT session_id FROM tasks WHERE task_id = ?")
            .bind(parent.0.to_string())
            .fetch_optional(&store.read_pool)
            .await;
    store.notify_runtime_event(RuntimeEventNotice::Task(parent));
    if let Ok(Some(session)) = session {
        if let Ok(id) = Uuid::parse_str(&session) {
            store
                .notify_runtime_event(RuntimeEventNotice::Session(zen_agent_domain::SessionId(id)));
        }
    }
}

pub(super) fn dimensions(limit: SubagentResourceLimit) -> [(&'static str, u64); 3] {
    [
        ("model_steps", u64::from(limit.model_steps)),
        ("input_tokens", limit.input_tokens),
        ("output_tokens", limit.output_tokens),
    ]
}

fn event_id(plan: Uuid, kind: &TaskEventKind) -> Uuid {
    Uuid::new_v5(&plan, kind.as_str().as_bytes())
}

pub(super) async fn append_event(
    db: &mut SqliteConnection,
    parent: &str,
    id: Uuid,
    kind: TaskEventKind,
    payload: Value,
    at: &str,
) -> Result<i64> {
    append_projected_event(db, parent, id, kind, payload, None, at).await
}

async fn append_projected_event(
    db: &mut SqliteConnection,
    parent: &str,
    id: Uuid,
    kind: TaskEventKind,
    payload: Value,
    operator_preview: Option<Value>,
    at: &str,
) -> Result<i64> {
    if !matches!(kind, TaskEventKind::SubagentDispatchCommitted) {
        // Publish the parent view in the same transaction as the task event.
        let payload = {
            let mut payload = payload.clone();
            payload["task_id"] = json!(parent);
            if let Some(preview) = operator_preview {
                payload["operator_preview"] = preview;
            }
            payload.to_string()
        };
        sqlx::query(
            "INSERT INTO runtime_events (event_id, session_id, sequence_no, event_kind, payload_json, recorded_at)
             SELECT ?1, t.session_id, COALESCE((SELECT MAX(e.sequence_no) FROM runtime_events e
                   WHERE e.session_id = t.session_id), 0) + 1,
                   ?2, json_set(?3, '$.turn_id', t.turn_id), ?4
             FROM tasks t WHERE t.task_id = ?5",
        ).bind(id.to_string()).bind(kind.as_str()).bind(payload).bind(at)
         .bind(parent).execute(&mut *db).await?;
    }
    Ok(sqlx::query_scalar(
        "INSERT INTO task_events (event_id, task_id, sequence_no, event_kind, payload_json, recorded_at)
         SELECT ?, ?, COALESCE(MAX(sequence_no), 0) + 1, ?, ?, ?
         FROM task_events WHERE task_id = ? RETURNING sequence_no",
    )
    .bind(id.to_string()).bind(parent).bind(kind.as_str()).bind(payload.to_string()).bind(at)
    .bind(parent).fetch_one(db).await?)
}

pub(super) async fn active_parent(
    db: &mut SqliteConnection,
    parent: &DelegationParent,
) -> Result<Option<SqliteRow>> {
    Ok(sqlx::query(
        "SELECT *, 'readonly' AS preset, NULL AS root_deadline, NULL AS policy_digest,
            NULL AS web_config_digest, NULL AS research_digest FROM active_subagent_parents
         WHERE task_id = ?1 AND session_id = ?2 AND turn_id = ?3 AND owner_id = ?4
         UNION ALL
         SELECT t.task_id,t.turn_id,t.workspace_id,s.session_id,s.owner_id,s.project_id,
            s.repository_binding_id,s.repository_binding_version,s.base_sha,s.head_branch,
            s.authorization_root,s.working_directory,'web_research',r.deadline_us,
            r.policy_digest,r.web_config_digest,r.research_digest
         FROM authorized_research_roots r JOIN tasks t ON t.task_id=r.root_task_id
         JOIN sessions s ON s.session_id=r.session_id
         WHERE r.root_task_id=?1 AND r.session_id=?2 AND t.turn_id=?3 AND r.owner_id=?4
           AND r.state='OPEN' AND t.lifecycle_state IN ('EXECUTING','WAITING_TOOL')",
    )
    .bind(parent.task_id.0.to_string())
    .bind(parent.session_id.0.to_string())
    .bind(parent.turn_id.to_string())
    .bind(parent.owner_id.to_string())
    .fetch_optional(db)
    .await?)
}

async fn receipt(
    db: &mut SqliteConnection,
    plan: Uuid,
    row: &SqliteRow,
) -> Result<DelegatedPlanReceipt> {
    let state = DelegatedTaskPlanState::parse(row.get("state"))?;
    let kind = match state {
        DelegatedTaskPlanState::Drafted => TaskEventKind::SubagentSpawnRequested,
        _ => TaskEventKind::SubagentSpawnDecided,
    };
    let next_cursor = sqlx::query_scalar("SELECT sequence_no FROM task_events WHERE event_id = ?")
        .bind(event_id(plan, &kind).to_string())
        .fetch_one(db)
        .await?;
    Ok(DelegatedPlanReceipt {
        plan_id: DelegatedTaskPlanId(plan),
        state,
        next_cursor,
        reason_code: row.get("decision_reason_code"),
        child_id: row
            .get::<Option<String>, _>("child_task_id")
            .map(|id| Uuid::parse_str(&id).map(TaskId))
            .transpose()?,
        expires_at_us: row.get("expires_at_us"),
        credential_id: row.get::<Option<String>, _>("credential_id")
            .map(|id| Uuid::parse_str(&id)).transpose()?,
    })
}

fn effective_tools(research: bool, requested: &[String]) -> Vec<String> {
    let allowed: &[&str] = if research { &SUBAGENT_WEB_RESEARCH_TOOLS } else { &SUBAGENT_READONLY_TOOLS };
    allowed.iter().copied()
        .filter(|tool| requested.iter().any(|name| name == tool))
        .map(str::to_owned)
        .collect()
}

// Domain order does not change authority. Sort only comparison copies so the
// credential and its recorded digest remain byte-for-byte unchanged.
fn replay_scope(mut scope: DelegatedResearchScope) -> DelegatedResearchScope {
    scope.include_domains.sort_unstable();
    scope.exclude_domains.sort_unstable();
    scope
}

// Reconstruct the approved input from the persisted plan. A retry may arrive
// later, but can neither extend its deadlines nor change the work or authority.
fn verify_replay(row: &SqliteRow, request: CreateDelegatedPlan) -> Result<()> {
    let saved: PlannedExecution = serde_json::from_str(row.get("execution_json"))?;
    ensure!(saved.parent == request.parent, "subagent.not_found_or_forbidden");
    let scope: DelegatedTaskScope = serde_json::from_str(row.get("scope_json"))?;
    let research = request.research.map(DelegatedResearchScope::normalized).transpose()?;
    let limits = DelegatedExecutionLimits {
        parent_deadline_us: saved.limits.parent_deadline_us,
        model_route_json: saved.limits.model_route_json.clone(),
        ..request.execution.clone()
    };
    ensure!(
        scope.goal == request.title
            && serde_json::from_str::<Value>(&scope.input_summary)?
                == json!({"task": request.task, "context": request.context})
            && scope.allowed_tools == effective_tools(research.is_some(), &request.allowed_tools)
            && saved.research.map(replay_scope) == research.map(replay_scope)
            && saved.max_children == request.max_children
            && saved.limits == limits
            && serde_json::from_str::<Value>(&saved.limits.model_route_json)?
                == serde_json::from_str::<Value>(&request.execution.model_route_json)?,
        "subagent.idempotency_conflict"
    );
    Ok(())
}

pub(super) async fn create(
    store: &SqliteRuntimeStateStore,
    request: CreateDelegatedPlan,
) -> Result<DelegatedPlanReceipt> {
    ensure!(
        !request.tool_call_id.is_empty(),
        "subagent.invalid_tool_call"
    );
    let parent_id = request.parent.task_id.0.to_string();
    let key = Uuid::new_v5(&request.parent.task_id.0, request.tool_call_id.as_bytes());
    let mut tx = store.pool.begin_with("BEGIN IMMEDIATE").await?;
    if let Some(row) = sqlx::query(
        "SELECT * FROM delegated_task_plans WHERE parent_task_id = ? AND request_key = ?",
    )
    .bind(&parent_id)
    .bind(key.to_string())
    .fetch_optional(&mut *tx)
    .await?
    {
        verify_replay(&row, request)?;
        let result = receipt(&mut tx, Uuid::parse_str(row.get("plan_id"))?, &row).await?;
        tx.commit().await?;
        return Ok(result);
    }

    let parent = active_parent(&mut tx, &request.parent)
        .await?
        .ok_or_else(|| anyhow::anyhow!("subagent.not_found_or_forbidden"))?;
    let research = request.research.map(DelegatedResearchScope::normalized).transpose()?;
    let is_research = research.is_some();
    ensure!(is_research == (parent.get::<&str, _>("preset") == "web_research"), "subagent.invalid_preset");
    if let Some(scope) = &research {
        ensure!(parent.get::<&str, _>("policy_digest") == request.execution.policy_digest
            && parent.get::<&str, _>("web_config_digest") == scope.web_config_digest
            && parent.get::<&str, _>("research_digest") == scope.research_digest
            && request.execution.parent_limit.model_steps == ResearchBudget::PARENT.model_steps
            && request.execution.child_limit.model_steps == ResearchBudget::CHILD.model_steps,
            "subagent.research_scope_changed");
    }
    let expires_at_us = request
        .expires_at_us
        .min(request.execution.parent_deadline_us)
        .min(parent.get::<Option<i64>, _>("root_deadline").unwrap_or(i64::MAX));
    ensure!(
        expires_at_us > epoch_us(request.now),
        "subagent.plan_expired"
    );
    ensure!(
        (1..=4).contains(&request.max_children),
        "subagent.invalid_limit"
    );
    ensure!(
        (1..=300).contains(&request.execution.child_wall_clock_secs),
        "subagent.invalid_limit"
    );
    ensure!(
        (1..=if is_research { ResearchBudget::CHILD.model_steps } else { 4 }).contains(&request.execution.child_limit.model_steps)
            && request.execution.child_limit.model_steps
                <= request.execution.parent_limit.model_steps,
        "subagent.invalid_limit"
    );
    ensure!(
        dimensions(request.execution.child_limit)
            .into_iter()
            .all(|(_, value)| value > 0),
        "subagent.invalid_limit"
    );
    ensure!(
        !request.title.trim().is_empty()
            && request.title.chars().count() <= SubagentPreset::MAX_TITLE_CHARS
            && !request.task.trim().is_empty()
            && request.task.chars().count() <= SubagentPreset::MAX_TASK_CHARS
            && request.context.chars().count() <= SubagentPreset::MAX_CONTEXT_CHARS,
        "subagent.invalid_plan"
    );
    let used: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM delegated_task_plans WHERE parent_task_id = ? AND request_key IS NOT NULL",
    ).bind(&parent_id).fetch_one(&mut *tx).await?;
    ensure!(
        used < i64::from(request.max_children),
        "subagent.child_limit"
    );

    let scope = DelegatedTaskScope {
        preset: if is_research { SubagentPreset::WebResearch } else { SubagentPreset::Readonly },
        workspace_id: parent.get("workspace_id"),
        session_id: request.parent.session_id.clone(),
        goal: request.title,
        input_summary: serde_json::to_string(
            &json!({ "task": request.task, "context": request.context }),
        )?,
        allowed_toolsets: vec![if is_research { "web" } else { "filesystem" }.to_owned()],
        denied_toolsets: Vec::new(),
        allowed_tools: effective_tools(is_research, &request.allowed_tools),
        sandbox_capabilities: if is_research { vec!["network".to_owned()] } else { Vec::new() },
        budget_cap_units: request.execution.child_limit.model_steps,
        approval_posture: if is_research { "bounded_research_credential" } else { "deny_required" }.to_owned(),
        skill_attachment_policy: if is_research { "server_research" } else { "none" }.to_owned(),
        memory_context_policy: "none".to_owned(),
        operator_reason: if is_research { "bounded Tavily research delegation" } else { "readonly delegation" }.to_owned(),
        redaction_marker: "parent_selected_context".to_owned(),
    };
    scope.validate()?;
    ensure!(!is_research || scope.allowed_tools.len() == SUBAGENT_WEB_RESEARCH_TOOLS.len(), "subagent.invalid_research_scope");
    let plan = Uuid::new_v4();
    let at = format_timestamp(request.now)?;
    let mut limits = request.execution;
    limits.parent_deadline_us = limits.parent_deadline_us.min(parent.get::<Option<i64>, _>("root_deadline").unwrap_or(i64::MAX));
    let execution = PlannedExecution {
        parent: request.parent,
        limits,
        max_children: request.max_children,
        research,
    };
    sqlx::query(
        "INSERT INTO delegated_task_plans
         (plan_id, parent_task_id, scope_json, propagation_policy, state, review_reason, created_at,
          request_key, expires_at_us, execution_json)
         VALUES (?, ?, ?, 'cancel_children_on_parent_cancel', 'drafted', '', ?, ?, ?, ?)",
    )
    .bind(plan.to_string())
    .bind(&parent_id)
    .bind(serde_json::to_string(&scope)?)
    .bind(&at)
    .bind(key.to_string())
    .bind(expires_at_us)
    .bind(serde_json::to_string(&execution)?)
    .execute(&mut *tx)
    .await?;
    let kind = TaskEventKind::SubagentSpawnRequested;
    let route: Value = serde_json::from_str(&execution.limits.model_route_json)?;
    // Only publish operator-facing fields. Never copy the context, route
    // configuration, or credential and policy bindings into session history.
    let research_preview = execution.research.as_ref().map(|research| json!({
        "include_domains": research.include_domains,
        "exclude_domains": research.exclude_domains,
        "allow_advanced": research.allow_advanced,
        "outbound": ["search_queries", "public_urls"],
    }));
    let next_cursor = append_projected_event(
        &mut tx,
        &parent_id,
        event_id(plan, &kind),
        kind,
        json!({ "plan_id": plan, "request_key": key, "expires_at_us": expires_at_us }),
        Some(json!({
            "title": review_excerpt(&scope.goal),
            "task_summary": review_excerpt(&request.task),
            "context_chars": request.context.chars().count(),
            "preset": scope.preset,
            "tools": scope.allowed_tools,
            "provider": route["provider"].as_str().map(review_excerpt),
            "model": route["model"].as_str().map(review_excerpt),
            "route_id": route["route_id"].as_str().map(review_excerpt),
            "limit": execution.limits.child_limit,
            "research": research_preview,
            "research_budget": execution.research.as_ref().map(|_| ResearchBudget::CHILD),
            "research_provider": execution.research.as_ref().map(|_| "tavily"),
            "expires_at_us": expires_at_us,
            "parent_deadline_us": execution.limits.parent_deadline_us,
            "child_wall_clock_secs": execution.limits.child_wall_clock_secs,
        })),
        &at,
    )
    .await?;
    tx.commit().await?;
    notify_parent(store, execution.parent.task_id).await;
    Ok(DelegatedPlanReceipt {
        plan_id: DelegatedTaskPlanId(plan),
        state: DelegatedTaskPlanState::Drafted,
        reason_code: None,
        child_id: None,
        expires_at_us,
        next_cursor,
        credential_id: None,
    })
}

pub(super) async fn receipt_for_parent(
    store: &SqliteRuntimeStateStore,
    parent: &DelegationParent,
    plan_id: &DelegatedTaskPlanId,
) -> Result<Option<DelegatedPlanReceipt>> {
    let mut db = store.read_pool.acquire().await?;
    let row = sqlx::query(
        "SELECT * FROM delegated_task_plans WHERE plan_id = ? AND parent_task_id = ?
         AND request_key IS NOT NULL AND execution_json IS NOT NULL",
    )
    .bind(plan_id.0.to_string())
    .bind(parent.task_id.0.to_string())
    .fetch_optional(&mut *db)
    .await?;
    let Some(row) = row else { return Ok(None) };
    let execution: PlannedExecution = serde_json::from_str(row.get("execution_json"))?;
    if execution.parent != *parent {
        return Ok(None);
    }
    Ok(Some(receipt(&mut db, plan_id.0, &row).await?))
}

pub(super) async fn review(
    store: &SqliteRuntimeStateStore,
    request: ReviewDelegatedPlan,
) -> Result<DelegatedPlanReceipt> {
    let mut tx = store.pool.begin_with("BEGIN IMMEDIATE").await?;
    let row = sqlx::query(
        "SELECT p.* FROM delegated_task_plans p
         JOIN tasks t ON t.task_id = p.parent_task_id JOIN sessions s ON s.session_id = t.session_id
         WHERE p.plan_id = ? AND p.request_key IS NOT NULL AND p.expires_at_us IS NOT NULL
           AND p.execution_json IS NOT NULL AND s.session_id = ? AND s.owner_id = ?
           AND s.session_kind = 'user' AND s.governance_stop_required = 0
           AND (s.owner_id = '00000000-0000-0000-0000-000000000000' OR (
                EXISTS (SELECT 1 FROM team_users u WHERE u.user_id = s.owner_id AND u.enabled = 1)
                AND (s.project_id IS NULL OR EXISTS (
                    SELECT 1 FROM team_projects p JOIN team_project_members m USING(project_id)
                    WHERE p.project_id = s.project_id AND m.user_id = s.owner_id AND p.enabled = 1
                ))
           ))",
    )
    .bind(request.plan_id.0.to_string())
    .bind(request.session_id.0.to_string())
    .bind(request.owner_id.to_string())
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| anyhow::anyhow!("subagent.not_found_or_forbidden"))?;
    if row.get::<&str, _>("state") != "drafted" {
        let result = receipt(&mut tx, request.plan_id.0, &row).await?;
        tx.commit().await?;
        return Ok(result);
    }
    ensure!(
        !request.review_reason.trim().is_empty() && request.review_reason.len() <= 4096,
        "subagent.invalid_review_reason"
    );
    let execution: PlannedExecution = serde_json::from_str(row.get("execution_json"))?;
    let parent = active_parent(&mut tx, &execution.parent).await?;
    let plan_mode_active = execution.research.is_none()
        && sqlx::query_scalar::<_, bool>(
            "SELECT enabled FROM session_plan_mode WHERE session_id = ?",
        )
        .bind(execution.parent.session_id.0.to_string())
        .fetch_optional(&mut *tx)
        .await?
        .unwrap_or(false);
    let expires_at_us = row.get("expires_at_us");
    let now_us = epoch_us(request.now);
    let at = format_timestamp(request.now)?;
    let mut credential_id = None;
    let (child, reason) = match parent {
        _ if now_us >= expires_at_us => (None, "subagent.plan_expired"),
        None => (None, "subagent.parent_inactive"),
        Some(_) if request.decision == DelegatedTaskPlanDecision::Reject => {
            (None, "subagent.plan_rejected")
        }
        Some(_) if plan_mode_active => (None, "subagent.plan_mode_active"),
        Some(parent) => {
            let scope: DelegatedTaskScope = serde_json::from_str(row.get("scope_json"))?;
            let parent_id = execution.parent.task_id.0.to_string();
            let research = execution.research.as_ref();
            ensure!((scope.preset == SubagentPreset::WebResearch) == research.is_some()
                && (parent.get::<&str, _>("preset") == "web_research") == research.is_some(),
                "subagent.invalid_preset");
            if let Some(binding) = research {
                ensure!(parent.get::<&str, _>("policy_digest") == execution.limits.policy_digest
                    && parent.get::<&str, _>("web_config_digest") == binding.web_config_digest
                    && parent.get::<&str, _>("research_digest") == binding.research_digest
                    && parent.get::<i64, _>("root_deadline") > now_us, "subagent.research_scope_changed");
                let approved: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM subagent_runs WHERE root_task_id=? AND preset='web_research'")
                    .bind(&parent_id).fetch_one(&mut *tx).await?;
                ensure!(approved < i64::from(ResearchBudget::MAX_CHILDREN), "subagent.child_limit");
            }
            match budget_for_child(&mut tx, &parent_id, &execution, &at[..10]).await? {
                Some(budget) => {
                    let child = approve(
                        &mut tx,
                        &parent,
                        &execution,
                        &scope,
                        row.get("request_key"),
                        &at,
                        now_us,
                    )
                    .await?;
                    for (dimension, root, child_limit) in budget {
                        reserve(&mut tx, &parent_id, None, dimension, root, &at).await?;
                        reserve(
                            &mut tx,
                            &parent_id,
                            Some(&child),
                            dimension,
                            child_limit,
                            &at,
                        )
                        .await?;
                    }
                    if let Some(binding) = research {
                        // Root allocation was created at admission; allocate only the child's
                        // immutable research share in this W2 transaction.
                        for (dimension, units) in ResearchBudget::CHILD.dimensions() {
                            if dimension != "model_steps" {
                                reserve(&mut tx, &parent_id, Some(&child), dimension, i64::from(units), &at).await?;
                            }
                        }
                        let id = Uuid::new_v4();
                        let scope_digest = research_scope_digest(request.plan_id.0, &scope, &execution)?;
                        let deadline: i64 = sqlx::query_scalar("SELECT deadline_us FROM subagent_runs WHERE child_task_id=?")
                            .bind(child.0.to_string()).fetch_one(&mut *tx).await?;
                        sqlx::query("INSERT INTO delegated_research_credentials
                           (credential_id,root_task_id,child_task_id,plan_id,workspace_id,owner_id,project_id,state,
                            issued_at_us,expires_at_us,policy_digest,web_config_digest,scope_digest,include_domains_json,
                            exclude_domains_json,allow_advanced,created_at,updated_at)
                           VALUES (?,?,?,?,?,?,?,'ACTIVE',?,?,?,?,?,?,?,0,?,?)")
                            .bind(id.to_string()).bind(&parent_id).bind(child.0.to_string()).bind(request.plan_id.0.to_string())
                            .bind(&scope.workspace_id).bind(execution.parent.owner_id.to_string())
                            .bind(parent.get::<Option<String>, _>("project_id")).bind(now_us).bind(deadline)
                            .bind(&execution.limits.policy_digest).bind(&binding.web_config_digest).bind(scope_digest)
                            .bind(serde_json::to_string(&binding.include_domains)?).bind(serde_json::to_string(&binding.exclude_domains)?)
                            .bind(&at).bind(&at).execute(&mut *tx).await?;
                        sqlx::query("UPDATE delegated_task_plans SET credential_id=? WHERE plan_id=?")
                            .bind(id.to_string()).bind(request.plan_id.0.to_string()).execute(&mut *tx).await?;
                        credential_id = Some(id);
                    }
                    (Some(child), "subagent.plan_approved")
                }
                None => (None, "subagent.budget_exceeded"),
            }
        }
    };
    let mut result = decide(
        &mut tx,
        request.plan_id.0,
        &execution.parent.task_id.0.to_string(),
        child,
        reason,
        &request.review_reason,
        expires_at_us,
        &at,
    )
    .await?;
    result.credential_id = credential_id;
    if credential_id.is_some() {
        let root = execution.parent.task_id.0.to_string();
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM subagent_runs WHERE root_task_id=? AND preset='web_research'")
            .bind(&root).fetch_one(&mut *tx).await?;
        if count == i64::from(ResearchBudget::MAX_CHILDREN) {
            sqlx::query("UPDATE delegation_roots SET state='SEALED',updated_at=? WHERE root_task_id=? AND state='OPEN'")
                .bind(&at).bind(&root).execute(&mut *tx).await?;
            super::delegation_root_store::reject_pending(&mut tx, &root, "subagent.root_sealed", &at).await?;
        }
    }
    tx.commit().await?;
    notify_parent(store, execution.parent.task_id).await;
    Ok(result)
}

pub(super) async fn decide(
    db: &mut SqliteConnection,
    plan: Uuid,
    parent: &str,
    child: Option<TaskId>,
    reason: &str,
    review_reason: &str,
    expires_at_us: i64,
    at: &str,
) -> Result<DelegatedPlanReceipt> {
    let state = if child.is_some() {
        DelegatedTaskPlanState::Approved
    } else {
        DelegatedTaskPlanState::Rejected
    };
    let changed = sqlx::query(
        "UPDATE delegated_task_plans SET state = ?, review_reason = ?, child_task_id = ?,
         reviewed_at = ?, decision_reason_code = ? WHERE plan_id = ? AND state = 'drafted'",
    )
    .bind(state.as_str())
    .bind(review_reason)
    .bind(child.as_ref().map(|id| id.0.to_string()))
    .bind(at)
    .bind(reason)
    .bind(plan.to_string())
    .execute(&mut *db)
    .await?
    .rows_affected();
    ensure!(changed == 1, "subagent.plan_already_decided");
    let kind = TaskEventKind::SubagentSpawnDecided;
    let next_cursor = append_event(
        db,
        parent,
        event_id(plan, &kind),
        kind,
        json!({ "plan_id": plan, "state": state, "child_id": child, "reason_code": reason }),
        at,
    )
    .await?;
    Ok(DelegatedPlanReceipt {
        plan_id: DelegatedTaskPlanId(plan),
        state,
        reason_code: Some(reason.to_owned()),
        child_id: child,
        expires_at_us,
        next_cursor,
        credential_id: None,
    })
}

async fn approve(
    db: &mut SqliteConnection,
    parent: &SqliteRow,
    execution: &PlannedExecution,
    scope: &DelegatedTaskScope,
    key: &str,
    at: &str,
    now_us: i64,
) -> Result<TaskId> {
    let session = Uuid::new_v4().to_string();
    let child = TaskId(Uuid::new_v4());
    let child_id = child.0.to_string();
    let parent_id = execution.parent.task_id.0.to_string();
    let parent_session = execution.parent.session_id.0.to_string();
    let source_root: String = parent.get("authorization_root");
    let (root, cwd) = if execution.parent.owner_id.is_nil() {
        (source_root, parent.get::<String, _>("working_directory"))
    } else {
        let source_root = std::path::Path::new(&source_root);
        ensure!(
            source_root.file_name().and_then(|name| name.to_str()) == Some(parent_session.as_str()),
            "subagent.workspace_scope_mismatch"
        );
        let root = source_root
            .with_file_name(&session)
            .to_string_lossy()
            .into_owned();
        (root.clone(), root)
    };
    let deadline_us = execution
        .limits
        .parent_deadline_us
        .min(now_us.saturating_add(i64::from(execution.limits.child_wall_clock_secs) * 1_000_000));
    sqlx::query(
        "INSERT INTO sessions
         (session_id, owner_id, project_id, workspace_id, lifecycle_state, created_at, updated_at,
          authorization_root, working_directory, session_kind)
         SELECT ?, owner_id, project_id, workspace_id, 'IDLE', ?, ?, ?, ?,
          'subagent' FROM sessions WHERE session_id = ?",
    )
    .bind(&session)
    .bind(at)
    .bind(at)
    .bind(root)
    .bind(cwd)
    .bind(&parent_session)
    .execute(&mut *db)
    .await?;
    sqlx::query(
        "INSERT INTO tasks (task_id, session_id, turn_id, workspace_id, input_text, lifecycle_state, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, 'QUEUED', ?, ?)",
    ).bind(&child_id).bind(&session).bind(Uuid::new_v4().to_string()).bind(&scope.workspace_id)
        .bind(&scope.input_summary).bind(at).bind(at).execute(&mut *db).await?;
    sqlx::query(
        "INSERT INTO subagent_runs (child_task_id, parent_task_id, root_task_id, parent_session_id,
          child_session_id, workspace_id, owner_id, project_id, preset, state, model_route_json,
          policy_digest, request_key, deadline_us, created_at, updated_at)
         VALUES (?1,?2,?2,?3,?4,?5,?6,?7,?13,'QUEUED',?8,?9,?10,?11,?12,?12)",
    )
    .bind(&child_id)
    .bind(&parent_id)
    .bind(&parent_session)
    .bind(&session)
    .bind(&scope.workspace_id)
    .bind(parent.get::<&str, _>("owner_id"))
    .bind(parent.get::<Option<String>, _>("project_id"))
    .bind(&execution.limits.model_route_json)
    .bind(&execution.limits.policy_digest)
    .bind(key)
    .bind(deadline_us)
    .bind(at)
    .bind(if scope.preset == SubagentPreset::WebResearch { "web_research" } else { "readonly" })
    .execute(&mut *db)
    .await?;
    let mut edge_scope = scope.clone();
    edge_scope.session_id.0 = Uuid::parse_str(&session)?;
    sqlx::query(
        "INSERT INTO task_graph_edges (edge_id, parent_task_id, child_task_id, relationship_kind, propagation_policy, scope_json, created_at)
         VALUES (?, ?, ?, 'delegated_subtask', 'cancel_children_on_parent_cancel', ?, ?)",
    ).bind(Uuid::new_v4().to_string()).bind(&parent_id).bind(&child_id)
        .bind(serde_json::to_string(&edge_scope)?).bind(at).execute(&mut *db).await?;
    Ok(child)
}

async fn budget_for_child(
    db: &mut SqliteConnection,
    root: &str,
    execution: &PlannedExecution,
    utc_day: &str,
) -> Result<Option<[(&'static str, i64, i64); 3]>> {
    let mut budget = [("", 0, 0); 3];
    let mut prior_root_tokens: i64 = 0;
    let mut new_root_tokens: i64 = 0;
    let parent = dimensions(execution.limits.parent_limit);
    let child = dimensions(execution.limits.child_limit);
    let hard = execution.limits.root_limit.map(dimensions);
    for (index, (dimension, child_limit)) in child.into_iter().enumerate() {
        let parent_limit = parent[index].1;
        let max_children = if execution.research.is_some() { ResearchBudget::MAX_CHILDREN } else { execution.max_children };
        let cap = parent_limit
            .saturating_add(child_limit.saturating_mul(max_children.into()))
            .min(hard.map_or(u64::MAX, |limit| limit[index].1));
        let cap = i64::try_from(cap)?;
        let child_limit = i64::try_from(child_limit)?;
        let (root_reservation, children): (i64, i64) = sqlx::query_as(
            "SELECT COALESCE(MAX(CASE WHEN child_task_id IS NULL THEN reserved END), 0),
                    COALESCE(SUM(CASE WHEN child_task_id IS NOT NULL THEN
                        CASE state WHEN 'RELEASED' THEN consumed ELSE reserved END ELSE 0 END), 0)
             FROM subagent_budget_reservations WHERE root_task_id = ? AND dimension = ?",
        )
        .bind(root)
        .bind(dimension)
        .fetch_one(&mut *db)
        .await?;
        let root_limit = root_reservation.max(i64::try_from(parent_limit)?);
        if execution.research.is_some() && root_reservation != i64::try_from(parent_limit)? {
            return Ok(None);
        }
        if root_limit
            .saturating_add(children)
            .saturating_add(child_limit)
            > cap
        {
            return Ok(None);
        }
        budget[index] = (dimension, root_limit, child_limit);
        if matches!(dimension, "input_tokens" | "output_tokens") {
            prior_root_tokens = prior_root_tokens.saturating_add(root_reservation);
            new_root_tokens = new_root_tokens.saturating_add(root_limit);
        }
    }
    if !execution.parent.owner_id.is_nil() {
        let owner = execution.parent.owner_id.to_string();
        let (held, _, root_booked) =
            super::team_tokens::readonly_token_holds(db, &owner, utc_day, Some(root)).await?;
        let remaining: i64 = sqlx::query_scalar(
            "SELECT MAX(u.daily_token_quota - COALESCE(d.settled_tokens, 0)
                - COALESCE(d.reserved_tokens, 0) - COALESCE((
                    SELECT SUM(b.reserved - b.consumed)
                    FROM subagent_budget_reservations b
                    JOIN subagent_runs r ON r.child_task_id = b.child_task_id
                    WHERE r.owner_id = u.user_id AND r.preset <> 'readonly'
                      AND r.state IN ('QUEUED', 'RUNNING')
                      AND b.state <> 'RELEASED' AND b.dimension IN ('input_tokens', 'output_tokens')
                ), 0), 0)
             FROM team_users u LEFT JOIN team_user_daily_tokens d
               ON d.user_id = u.user_id AND d.date_utc = ?2
             WHERE u.user_id = ?1 AND u.enabled = 1",
        )
        .bind(&owner)
        .bind(utc_day)
        .fetch_one(&mut *db)
        .await?;
        let root_growth = (new_root_tokens - root_booked).max(0)
            - (prior_root_tokens - root_booked).max(0);
        let child = execution.limits.child_limit;
        let new_hold = child.input_tokens.saturating_add(child.output_tokens)
            .saturating_add(u64::try_from(root_growth)?);
        if new_hold > u64::try_from((remaining - held).max(0))? {
            return Ok(None);
        }
    }
    Ok(Some(budget))
}

async fn reserve(
    db: &mut SqliteConnection,
    root: &str,
    child: Option<&TaskId>,
    dimension: &str,
    limit: i64,
    at: &str,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO subagent_budget_reservations
         (reservation_id, root_task_id, child_task_id, dimension, reserved, state, created_at, updated_at)
         VALUES (?1,?2,?3,?4,?5,'RESERVED',?6,?6)
         ON CONFLICT(root_task_id, dimension) WHERE child_task_id IS NULL
         DO UPDATE SET reserved = MAX(reserved, excluded.reserved), updated_at = excluded.updated_at",
    ).bind(Uuid::new_v4().to_string()).bind(root).bind(child.map(|id| id.0.to_string()))
        .bind(dimension).bind(limit).bind(at).execute(db).await?;
    Ok(())
}
