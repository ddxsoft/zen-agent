//! Owner-scoped HTTP collaboration API for Team Web Workbench (S2).
use crate::team_auth::TeamIngress;
use crate::web_retrieval::{research_scope, unavailable_research_creation, WebResearchGrantView};
use anyhow::Result;
use axum::{
    extract::{DefaultBodyLimit, Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
    Extension, Json, Router,
};
use serde::{Deserialize, Serialize};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};
use zen_agent_app::team_resources::TeamResourceService;
use zen_agent_app::{
    project_transcript, RespondApprovalOptions, SubmitPromptInput, TrustedIngressContext,
};
use zen_agent_domain::{
    ActorContext, ApprovalScope, ApprovalTtlPolicy, ApproverRoute, InteractionDecision,
    InteractionId, InteractionKind, ScopedApprovalRequestId,
    ScopedApprovalRequestRecord, SessionId, SessionLifecycleState, SessionRecord, TaskRecord,
    WorkspaceArtifact, WorkspaceSaveInput, DEFAULT_APPROVAL_REQUEST_TTL_SECONDS,
    WebResearchGrantLimits, WebResearchScope,
    MAX_EXACT_RULE_GRANT_TTL_SECONDS, MAX_SESSION_GRANT_TTL_SECONDS,
};
use zen_agent_ports::{
    ApprovalAuthorityStorePort, RuntimeEventStorePort, SessionListQuery, SessionStorePort,
    TaskStorePort, TeamIdentityStorePort, WebResearchGrantStorePort, WorkspaceFileStorePort,
};

pub(crate) fn router() -> Router<TeamIngress> {
    Router::new()
        .route("/api/v1/sessions", get(list_sessions))
        .route("/api/v1/sessions/:id", get(session_detail))
        .route(
            "/api/v1/sessions/:id/web-research-grant",
            get(get_research_grant)
                .post(create_research_grant)
                .delete(revoke_research_grant)
                .layer(DefaultBodyLimit::max(8 * 1024)),
        )
        .route("/api/v1/sessions/:id/events", get(session_events_sse))
        .route("/api/v1/sessions/:id/delegated-plans/:plan_id/review",
            post(review_subagent_plan).layer(DefaultBodyLimit::max(8 * 1024)))
        .route("/api/v1/sessions/:id/tasks/:task_id/subagents", get(list_subagents))
        .route("/api/v1/sessions/:id/tasks/:task_id/subagents/:child_id/cancel", post(cancel_subagent))
        .route("/api/v1/sessions/:id/cancel", post(cancel_session_turn))
        .route("/api/v1/sessions/:id/plan-mode", post(set_session_plan_mode))
        .route("/api/v1/sessions/:id/interactions/pending", get(get_pending_interaction))
        .route("/api/v1/sessions/:id/interactions/:interaction_id/resolve",
            post(resolve_interaction).layer(DefaultBodyLimit::max(64 * 1024)))
        .route(
            "/api/v1/sessions/:id/prompts",
            post(submit_prompt).layer(DefaultBodyLimit::max(64 * 1024)),
        )
        .route(
            "/api/v1/sessions/:id/approvals/:req_id/decide",
            post(decide_approval),
        )
        .route(
            "/api/v1/sessions/:id/artifacts/:artifact_id/save",
            post(save_session_artifact),
        )
        .route("/api/v1/approvals/pending", get(list_pending_approvals))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SessionsQuery {
    workspace_id: Option<String>,
    status: Option<String>,
    cursor: Option<uuid::Uuid>,
    limit: Option<u16>,
}

#[derive(Serialize)]
struct SessionSummaryView {
    session_id: String,
    workspace_id: String,
    project_id: Option<String>,
    lifecycle_state: String,
    created_at: String,
    updated_at: String,
    latest_task_state: Option<String>,
    title_summary: Option<String>,
    pending_approval_count: usize,
}

#[derive(Serialize)]
struct SessionsPageView {
    items: Vec<SessionSummaryView>,
    next_cursor: Option<String>,
}

#[derive(Serialize)]
struct SessionMetaView {
    session_id: String,
    workspace_id: String,
    project_id: Option<String>,
    lifecycle_state: String,
    created_at: String,
    updated_at: String,
}

#[derive(Serialize)]
struct SessionMessageView {
    sequence_no: i64,
    role: String,
    text: String,
    source_event_type: String,
    recorded_at: String,
}

#[derive(Serialize)]
struct SessionTaskView {
    task_id: String,
    turn_id: String,
    workspace_id: String,
    input_text: String,
    lifecycle_state: String,
    created_at: String,
    updated_at: String,
}

#[derive(Serialize)]
struct PendingApprovalView {
    request_id: String,
    session_id: String,
    task_id: String,
    turn_id: String,
    tool_call_id: String,
    tool_name: String,
    risk_classes: Vec<String>,
    reason_codes: Vec<String>,
    approver_route: String,
    requested_scope: String,
    legal_scopes: Vec<String>,
    safe_action: String,
    argument_shape_json: String,
    state: String,
    expires_at: String,
    created_at: String,
    updated_at: String,
    can_approve: bool,
    can_deny: bool,
    is_owner: bool,
}

#[derive(Serialize)]
struct SessionDetailView {
    session: SessionMetaView,
    plan_mode: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    execution_todo: Option<zen_agent_domain::ExecutionTodo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    next_before_seq: Option<i64>,
    messages: Vec<SessionMessageView>,
    tasks: Vec<SessionTaskView>,
    pending_approvals: Vec<PendingApprovalView>,
    artifacts: Vec<WorkspaceArtifact>,
    web_research_grant: Option<WebResearchGrantView>,
}

fn store(ingress: &TeamIngress) -> Result<&zen_agent_adapters::SqliteRuntimeStateStore> {
    ingress
        .team_audit
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("session.unavailable"))
}

fn max_ttl_policy() -> Result<ApprovalTtlPolicy> {
    ApprovalTtlPolicy::new(
        DEFAULT_APPROVAL_REQUEST_TTL_SECONDS,
        MAX_SESSION_GRANT_TTL_SECONDS,
        MAX_EXACT_RULE_GRANT_TTL_SECONDS,
    )
}

fn rfc3339(value: OffsetDateTime) -> Result<String> {
    Ok(value.format(&Rfc3339)?)
}

fn map_status_filter(status: Option<&str>) -> Result<Option<SessionLifecycleState>> {
    let Some(raw) = status.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    match raw.to_ascii_uppercase().as_str() {
        "IDLE" => Ok(Some(SessionLifecycleState::Idle)),
        "INTERRUPTED" => Ok(Some(SessionLifecycleState::Interrupted)),
        _ => anyhow::bail!("session.invalid_status"),
    }
}

fn session_meta(record: &SessionRecord) -> Result<SessionMetaView> {
    Ok(SessionMetaView {
        session_id: record.session_id.0.to_string(),
        workspace_id: record.workspace_id.clone(),
        project_id: record.project_id.map(|id| id.0.to_string()),
        lifecycle_state: record.lifecycle_state.as_str().to_owned(),
        created_at: rfc3339(record.created_at)?,
        updated_at: rfc3339(record.updated_at)?,
    })
}

fn map_task(task: TaskRecord) -> Result<SessionTaskView> {
    Ok(SessionTaskView {
        task_id: task.task_id.0.to_string(),
        turn_id: task.turn_id,
        workspace_id: task.workspace_id,
        input_text: task.input_text,
        lifecycle_state: task.lifecycle_state.as_str().to_owned(),
        created_at: rfc3339(task.created_at)?,
        updated_at: rfc3339(task.updated_at)?,
    })
}

fn pending_approval_view(
    is_owner: bool,
    record: ScopedApprovalRequestRecord,
) -> Result<PendingApprovalView> {
    let can_approve = match record.approver_route {
        ApproverRoute::SelfApproval => is_owner,
        ApproverRoute::ProjectMaintainer => !is_owner,
    };
    let can_deny = true;
    Ok(PendingApprovalView {
        request_id: record.request_id.to_string(),
        session_id: record.session_id.0.to_string(),
        task_id: record.task_id.0.to_string(),
        turn_id: record.turn_id,
        tool_call_id: record.tool_call_id,
        tool_name: record.tool_name,
        risk_classes: record
            .risk_classes
            .into_iter()
            .map(|r| r.as_str().to_owned())
            .collect(),
        reason_codes: record.reason_codes.into_iter().collect(),
        approver_route: record.approver_route.as_str().to_owned(),
        requested_scope: record.requested_scope.as_str().to_owned(),
        legal_scopes: record
            .legal_scopes
            .into_iter()
            .map(|s| s.as_str().to_owned())
            .collect(),
        safe_action: record.summary.execution_summary.safe_action,
        argument_shape_json: record.summary.execution_summary.argument_shape_json,
        state: serde_json::to_value(record.state)?
            .as_str()
            .unwrap_or("pending")
            .to_ascii_uppercase(),
        expires_at: rfc3339(record.expires_at)?,
        created_at: rfc3339(record.created_at)?,
        updated_at: rfc3339(record.updated_at)?,
        can_approve,
        can_deny,
        is_owner,
    })
}

fn truncate_preview(input: &str) -> String {
    let clean = input.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = clean.chars();
    let head: String = chars.by_ref().take(48).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

fn error_response(error: anyhow::Error) -> Response {
    let code = error.to_string();
    let status = match code.as_str() {
        "session.not_found"
        | "session not found"
        | "workspace.not_found"
        | "team.resource.not_found"
        | "subagent.not_found_or_forbidden"
        | "approval.not_found"
        | "approval request not found" => StatusCode::NOT_FOUND,
        "team.resource.denied"
        | "team.execution.denied"
        | "team.approval.denied"
        | "team.approval.self_forbidden"
        | "team.approval.maintainer_required"
        | "team.approval.actor_required" => StatusCode::FORBIDDEN,
        "session.interrupted"
        | "session interrupted"
        | "interaction.revision_conflict"
        | "interaction.plan_review_pending"
        | "turn.session_busy"
        | "prompt.turn_id.conflict"
        | "workspace.version_conflict"
        | "approval.request.conflict"
        | "approval request already resolved"
        | "approval.correlation.mismatch"
        | "web.grant_revoked"
        | "research.workflow_disabled"
        | "subagent.disabled"
        | "subagent.model_route_unavailable"
        | "web.setup_needed"
        | "web.provider_qualification_required"
        | "web.research_interaction_unavailable" => StatusCode::CONFLICT,
        "workspace.file_too_large" | "workspace.quota_exceeded" => StatusCode::PAYLOAD_TOO_LARGE,
        "session.container_capacity" | "team.tokens.quota_exceeded" => {
            StatusCode::TOO_MANY_REQUESTS
        }
        "session.invalid_status"
        | "session.invalid_cursor"
        | "session.invalid_prompt"
        | "subagent.invalid_preset"
        | "subagent.invalid_review_reason"
        | "subagent.readonly_research_conflict"
        | "interaction.invalid_decision"
        | "session.unknown_model_profile"
        | "prompt.turn_id.invalid"
        | "workspace.invalid_logical_path"
        | "workspace.version_invalid"
        | "approval.invalid_request_id"
        | "approval.invalid_decision"
        | "approval.invalid_scope"
        | "approval.invalid_timestamp"
        | "approval.invalid_note"
        | "unsupported approval decision"
        | "approval.scope.explicit_with_legacy_remember"
        | "approval.scope.unavailable"
        | "approval.correlation.partial"
        | "retrieval.invalid_argument" => StatusCode::BAD_REQUEST,
        _ => StatusCode::SERVICE_UNAVAILABLE,
    };
    let body_code =
        if status == StatusCode::SERVICE_UNAVAILABLE && code != "session.recovery_required" {
            "session.unavailable"
        } else {
            match code.as_str() {
                "session not found" => "session.not_found",
                "session interrupted" => "session.interrupted",
                "approval request not found" => "approval.not_found",
                "approval request already resolved" => "approval.request.conflict",
                _ => &code,
            }
        };
    zen_agent_http::team::TeamApiError::from_code(status, body_code.to_owned()).into_response()
}

async fn owner_research_scope(
    store: &zen_agent_adapters::SqliteRuntimeStateStore,
    actor: &ActorContext,
    id: uuid::Uuid,
) -> Result<WebResearchScope> {
    let resources = TeamResourceService::new(std::sync::Arc::new(store.clone()));
    resources
        .get_session(actor, &SessionId(id))
        .await?
        .as_ref()
        .map(research_scope)
        .ok_or_else(|| anyhow::anyhow!("session.not_found"))
}

async fn get_research_grant(
    State(ingress): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Path(id): Path<uuid::Uuid>,
) -> Response {
    let result = async {
        let store = store(&ingress)?;
        let scope = owner_research_scope(store, &actor, id).await?;
        let now = OffsetDateTime::now_utc();
        store.current_web_research_grant(&scope, now).await?
            .map(|grant| WebResearchGrantView::from_grant(grant, now))
            .transpose()
    }.await;
    research_grant_response(result)
}

async fn create_research_grant(
    State(ingress): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Path(id): Path<uuid::Uuid>,
    Json(limits): Json<WebResearchGrantLimits>,
) -> Response {
    let result = async {
        owner_research_scope(store(&ingress)?, &actor, id).await?;
        Err(unavailable_research_creation(limits))
    }.await;
    research_grant_response(result)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RevokeResearchGrantBody {
    grant_id: uuid::Uuid,
    authorization_revision: u64,
}

async fn revoke_research_grant(
    State(ingress): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Path(id): Path<uuid::Uuid>,
    Json(revoke): Json<RevokeResearchGrantBody>,
) -> Response {
    let result = async {
        let store = store(&ingress)?;
        let scope = owner_research_scope(store, &actor, id).await?;
        let now = OffsetDateTime::now_utc();
        let grant = store.revoke_web_research_grant(&scope, revoke.grant_id, revoke.authorization_revision, now).await
            .map_err(|error| {
                if error.to_string() == "web.actor_mismatch" { anyhow::anyhow!("session.not_found") } else { error }
            })?;
        Ok(Some(WebResearchGrantView::from_grant(grant, now)?))
    }.await;
    research_grant_response(result)
}

fn research_grant_response(result: Result<Option<WebResearchGrantView>>) -> Response {
    match result {
        Ok(grant) => Json(serde_json::json!({"grant": grant, "creation_available": false})).into_response(),
        Err(error) => error_response(error),
    }
}

async fn list_sessions(
    State(ingress): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Query(query): Query<SessionsQuery>,
) -> Response {
    let result = async {
        let store = store(&ingress)?;
        let resources = TeamResourceService::new(std::sync::Arc::new(store.clone()));
        resources.check_actor(&actor).await?;

        let workspace_filter = query
            .workspace_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let status_filter = map_status_filter(query.status.as_deref())?;
        let limit = usize::from(query.limit.unwrap_or(50)).clamp(1, 100);
        let fetch_limit = (limit + 1).min(100);
        let after = query.cursor.map(SessionId);

        let mut records = store
            .list_sessions_for_owner_in_workspace(
                &actor.user_id(),
                workspace_filter,
                SessionListQuery {
                    limit: fetch_limit,
                    status_filter: status_filter.clone(),
                },
                after.as_ref(),
            )
            .await?;

        // The store caps every query at 100, so a maximum-size page cannot
        // over-fetch. Probe after its last record using the same owner/filter.
        let has_more = if fetch_limit == limit && records.len() == limit {
            !store
                .list_sessions_for_owner_in_workspace(
                    &actor.user_id(),
                    workspace_filter,
                    SessionListQuery {
                        limit: 1,
                        status_filter,
                    },
                    records.last().map(|record| &record.session_id),
                )
                .await?
                .is_empty()
        } else {
            records.len() > limit
        };
        if has_more {
            records.truncate(limit);
        }

        let now = OffsetDateTime::now_utc();
        let session_ids: Vec<SessionId> = records
            .iter()
            .map(|record| record.session_id.clone())
            .collect();
        let summaries = store
            .summarize_sessions_for_owner(&actor.user_id(), &session_ids, now)
            .await?;
        let mut items = Vec::with_capacity(records.len());
        for record in &records {
            let summary = summaries.get(&record.session_id);
            items.push(SessionSummaryView {
                session_id: record.session_id.0.to_string(),
                workspace_id: record.workspace_id.clone(),
                project_id: record.project_id.map(|id| id.0.to_string()),
                lifecycle_state: record.lifecycle_state.as_str().to_owned(),
                created_at: rfc3339(record.created_at)?,
                updated_at: rfc3339(record.updated_at)?,
                latest_task_state: summary.and_then(|s| s.latest_task_state.clone()),
                title_summary: summary
                    .and_then(|s| s.latest_task_input_text.as_deref())
                    .map(truncate_preview)
                    .filter(|s| !s.is_empty()),
                pending_approval_count: summary.map_or(0, |s| s.pending_approval_count),
            });
        }
        let next_cursor = if has_more {
            items.last().map(|item| item.session_id.clone())
        } else {
            None
        };
        Ok::<_, anyhow::Error>(SessionsPageView { items, next_cursor })
    }
    .await;

    match result {
        Ok(page) => Json(page).into_response(),
        Err(err) => error_response(err),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SessionDetailQuery {
    #[serde(default)]
    message_limit: Option<u16>,
    #[serde(default)]
    before_seq: Option<i64>,
}

async fn session_detail(
    State(ingress): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Path(id): Path<uuid::Uuid>,
    Query(query): Query<SessionDetailQuery>,
) -> Response {
    let result = async {
        let store = store(&ingress)?;
        let resources = TeamResourceService::new(std::sync::Arc::new(store.clone()));
        resources.check_actor(&actor).await?;

        let session_id = SessionId(id);
        let record = resources
            .get_session(&actor, &session_id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("session.not_found"))?;

        let event_limit = usize::from(query.message_limit.unwrap_or(200).clamp(1, 500));
        let events = store
            .list_session_transcript_events_before_for_owner(
                &actor.user_id(),
                &session_id,
                query.before_seq,
                event_limit,
            )
            .await?;
        let next_before_seq = if events.len() >= event_limit {
            events.first().map(|e| e.sequence_no)
        } else {
            None
        };
        let mut messages = project_transcript(&events)?
            .into_iter()
            .map(|item| {
                Ok(SessionMessageView {
                    sequence_no: item.sequence_no,
                    role: item.role.as_str().to_owned(),
                    text: item.text,
                    source_event_type: item.source_event_type,
                    recorded_at: rfc3339(item.recorded_at)?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        if let Some(limit) = query.message_limit.map(usize::from) {
            if messages.len() > limit {
                messages = messages.split_off(messages.len() - limit);
            }
        }

        let tasks = store
            .list_session_tasks_for_owner(&actor.user_id(), &session_id, 50)
            .await?
            .into_iter()
            .map(map_task)
            .collect::<Result<Vec<_>>>()?;

        let now = OffsetDateTime::now_utc();
        let ttl_policy = max_ttl_policy()?;
        let pending_approvals = store
            .list_pending_approvals_for_session_owner(
                &actor.user_id(),
                &session_id,
                50,
                now,
                &ttl_policy,
            )
            .await?
            .into_iter()
            .map(|req| pending_approval_view(true, req))
            .collect::<Result<Vec<_>>>()?;

        let artifacts = store
            .list_session_artifacts_for_owner(&actor.user_id(), &session_id)
            .await?;

        let plan_mode = match ingress.governance_app.as_ref() {
            Some(app) => app.is_session_plan_mode(&session_id).await?,
            None => false,
        };
        let execution_todo = zen_agent_ports::TurnInteractionStorePort::execution_todo(store, &session_id).await?;
        let web_research_grant = store
            .current_web_research_grant(&research_scope(&record), now)
            .await?
            .map(|grant| WebResearchGrantView::from_grant(grant, now))
            .transpose()?;

        Ok::<_, anyhow::Error>(SessionDetailView {
            session: session_meta(&record)?,
            plan_mode,
            execution_todo,
            next_before_seq,
            messages,
            tasks,
            pending_approvals,
            artifacts,
            web_research_grant,
        })
    }
    .await;

    match result {
        Ok(detail) => Json(detail).into_response(),
        Err(err) => error_response(err),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PendingApprovalsQuery {
    #[serde(default)]
    limit: Option<u16>,
}

async fn list_pending_approvals(
    State(ingress): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Query(query): Query<PendingApprovalsQuery>,
) -> Response {
    let result = async {
        let store = store(&ingress)?;
        let resources = TeamResourceService::new(std::sync::Arc::new(store.clone()));
        resources.check_actor(&actor).await?;

        let now = OffsetDateTime::now_utc();
        let ttl_policy = max_ttl_policy()?;
        let owned_sessions: std::collections::HashSet<SessionId> = store
            .list_sessions_for_owner(
                &actor.user_id(),
                SessionListQuery {
                    limit: 100,
                    status_filter: None,
                },
                None,
            )
            .await?
            .into_iter()
            .map(|s| s.session_id)
            .collect();

        let page_limit = usize::from(query.limit.unwrap_or(50).clamp(1, 100));
        let rows = store
            .list_pending_approvals_for_decider(&actor.user_id(), page_limit, now, &ttl_policy)
            .await?;
        let mut items = Vec::with_capacity(rows.len());
        for req in rows {
            let is_owner = if owned_sessions.contains(&req.session_id) {
                true
            } else {
                store
                    .get_session_for_owner(&actor.user_id(), &req.session_id)
                    .await?
                    .is_some()
            };
            items.push(pending_approval_view(is_owner, req)?);
        }
        Ok::<_, anyhow::Error>(serde_json::json!({ "items": items }))
    }
    .await;

    match result {
        Ok(value) => Json(value).into_response(),
        Err(err) => error_response(err),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SessionEventsQuery {
    #[serde(default)]
    after_seq: Option<i64>,
}

async fn session_events_sse(
    State(ingress): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Extension(token): Extension<crate::team_auth::TeamTokenHash>,
    headers: axum::http::HeaderMap,
    Path(id): Path<uuid::Uuid>,
    Query(query): Query<SessionEventsQuery>,
) -> Response {
    let setup = async {
        let store = store(&ingress)?.clone();
        let resources = TeamResourceService::new(std::sync::Arc::new(store.clone()));
        token.require_current(&store, &actor).await?;
        resources.check_actor(&actor).await?;
        let session_id = SessionId(id);
        resources
            .get_session(&actor, &session_id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("session.not_found"))?;
        Ok::<_, anyhow::Error>((store, session_id))
    }
    .await;
    let (store, session_id) = match setup {
        Ok(value) => value,
        Err(err) => return error_response(err),
    };

    let mut event_rx = store.subscribe_runtime_events();
    let mut revocation_rx = store.subscribe_revocations();
    let shutdown_token = ingress.shutdown_token.clone();
    let owner_id = actor.user_id();
    let last_event_id = headers
        .get("last-event-id")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<i64>().ok());
    let after_seq = last_event_id.or(query.after_seq).unwrap_or(0);
    let (tx, rx) = tokio::sync::mpsc::channel::<
        std::result::Result<axum::response::sse::Event, std::convert::Infallible>,
    >(64);

    tokio::spawn(async move {
        let resources = TeamResourceService::new(std::sync::Arc::new(store.clone()));
        let mut last_seq = after_seq;
        let flush_new =
            |last_seq: &mut i64,
             tx: &tokio::sync::mpsc::Sender<
                std::result::Result<axum::response::sse::Event, std::convert::Infallible>,
            >,
             events: Vec<zen_agent_domain::RuntimeEventRecord>| {
                let mut outbound = Vec::new();
                for event in events {
                    if event.sequence_no <= *last_seq {
                        continue;
                    }
                    *last_seq = event.sequence_no;
                    let payload = serde_json::json!({
                        "event_id": event.event_id.0.to_string(),
                        "sequence_no": event.sequence_no,
                        "event_type": event.event_kind.as_str(),
                        "payload_json": event.payload_json,
                        "recorded_at": rfc3339(event.recorded_at).unwrap_or_default(),
                    });
                    outbound.push(
                        axum::response::sse::Event::default()
                            .id(event.sequence_no.to_string())
                            .event("runtime_event")
                            .data(payload.to_string()),
                    );
                }
                let _ = tx;
                outbound
            };

        if let Ok(initial) = store
            .list_team_session_live_events(&owner_id, &session_id, 200)
            .await
        {
            for sse_event in flush_new(&mut last_seq, &tx, initial) {
                if tx.send(Ok(sse_event)).await.is_err() {
                    return;
                }
            }
        }

        let mut fallback_tick = tokio::time::interval(std::time::Duration::from_secs(2));
        fallback_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut last_auth_recheck = tokio::time::Instant::now();
        let auth_recheck_ttl = std::time::Duration::from_secs(5);
        loop {
            tokio::select! {
                _ = tx.closed() => break,
                _ = shutdown_token.cancelled() => break,
                rev = revocation_rx.recv() => {
                    match rev {
                        Ok(zen_agent_adapters::RevocationNotice::Token { token_hash }) if token_hash == token.0 => break,
                        Ok(zen_agent_adapters::RevocationNotice::User { user_id }) if user_id == owner_id => break,
                        Ok(zen_agent_adapters::RevocationNotice::Governance)
                        | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                            let still_valid = token.require_current(&store, &actor).await.is_ok()
                                && resources
                                    .get_session(&actor, &session_id)
                                    .await
                                    .ok()
                                    .flatten()
                                    .is_some();
                            if !still_valid {
                                break;
                            }
                            last_auth_recheck = tokio::time::Instant::now();
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                        _ => {}
                    }
                }
                notice = event_rx.recv() => {
                    let relevant = match notice {
                        Ok(zen_agent_adapters::RuntimeEventNotice::Session(sid)) => {
                            sid == session_id
                        }
                        Ok(zen_agent_adapters::RuntimeEventNotice::Task(_)) => false,
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => true,
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    };
                    if relevant {
                        if let Ok(events) = store.list_team_session_live_events(&owner_id, &session_id, 200).await {
                            for sse_event in flush_new(&mut last_seq, &tx, events) {
                                if tx.send(Ok(sse_event)).await.is_err() {
                                    return;
                                }
                            }
                        }
                    }
                }
                _ = fallback_tick.tick() => {
                    if last_auth_recheck.elapsed() >= auth_recheck_ttl {
                        let still_valid = token.require_current(&store, &actor).await.is_ok()
                            && resources
                                .get_session(&actor, &session_id)
                                .await
                                .ok()
                                .flatten()
                                .is_some();
                        if !still_valid {
                            break;
                        }
                        last_auth_recheck = tokio::time::Instant::now();
                    }
                    if let Ok(events) = store.list_team_session_live_events(&owner_id, &session_id, 200).await {
                        for sse_event in flush_new(&mut last_seq, &tx, events) {
                            if tx.send(Ok(sse_event)).await.is_err() {
                                return;
                            }
                        }
                    }
                }
            }
        }
    });

    axum::response::sse::Sse::new(tokio_stream::wrappers::ReceiverStream::new(rx))
        .keep_alive(
            axum::response::sse::KeepAlive::new()
                .interval(std::time::Duration::from_secs(15))
                .text("ping"),
        )
        .into_response()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SetPlanModeBody {
    enabled: bool,
}

async fn set_session_plan_mode(
    State(ingress): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Path(id): Path<uuid::Uuid>,
    Json(body): Json<SetPlanModeBody>,
) -> Response {
    let result = async {
        let store = store(&ingress)?;
        let resources = TeamResourceService::new(std::sync::Arc::new(store.clone()));
        resources.check_actor(&actor).await?;
        let session_id = SessionId(id);
        resources
            .get_session(&actor, &session_id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("session.not_found"))?;
        let app = ingress
            .governance_app
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("session.unavailable"))?;
        app.set_session_plan_mode(&session_id, body.enabled).await?;
        Ok::<_, anyhow::Error>(serde_json::json!({
            "session_id": id.to_string(),
            "plan_mode": body.enabled,
        }))
    }
    .await;
    match result {
        Ok(value) => Json(value).into_response(),
        Err(err) => error_response(err),
    }
}

async fn cancel_session_turn(
    State(ingress): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Path(id): Path<uuid::Uuid>,
) -> Response {
    let result = async {
        let store = store(&ingress)?;
        let resources = TeamResourceService::new(std::sync::Arc::new(store.clone()));
        resources.check_actor(&actor).await?;
        let session_id = SessionId(id);
        resources
            .get_session(&actor, &session_id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("session.not_found"))?;

        let mut cooperative_cancel = false;
        let mut aborted_in_flight = false;
        let mut canceled_tasks = 0usize;
        if let Some(app) = &ingress.governance_app {
            if let Ok(Some(cancel_result)) = app
                .session()
                .cancel_active_session_turn(
                    session_id.0.to_string(),
                    "canceled by user via team web".into(),
                    format!("team-web-cancel-{}", uuid::Uuid::new_v4()),
                )
                .await
            {
                if matches!(
                    cancel_result.outcome,
                    zen_agent_app::CancelTurnOutcome::Accepted
                        | zen_agent_app::CancelTurnOutcome::AlreadyCancelling
                ) {
                    cooperative_cancel = true;
                }
            }
        }
        // Only abort background prompt tasks that have not yet registered an active turn in
        // TurnCancellationRegistry; registered turns unwind cooperatively so container processes
        // and terminal DB states are cleaned up cleanly instead of dropped mid-flight.
        if !cooperative_cancel {
            if let Some(handles) = ingress.active_prompt_tasks.lock().await.remove(&id) {
                for handle in handles.into_values() {
                    handle.abort();
                    aborted_in_flight = true;
                }
            }
        }
        if let Some(app) = &ingress.governance_app {
            let tasks = store
                .list_session_tasks_for_owner(&actor.user_id(), &session_id, 20)
                .await?;
            for task in tasks {
                if task.lifecycle_state == zen_agent_domain::TaskLifecycleState::WaitingInteraction {
                    let cancelled = app.session().cancel_turn(zen_agent_app::CancelTurnInput {
                        session_id: session_id.0.to_string(),
                        turn_id: task.turn_id,
                        reason: "canceled by user via team web".into(),
                        request_id: uuid::Uuid::new_v4().to_string(),
                    }).await?;
                    if cancelled.outcome == zen_agent_app::CancelTurnOutcome::Accepted {
                        canceled_tasks += 1;
                    }
                    continue;
                }
                if matches!(
                    task.lifecycle_state,
                    zen_agent_domain::TaskLifecycleState::Queued
                        | zen_agent_domain::TaskLifecycleState::Planned
                        | zen_agent_domain::TaskLifecycleState::WaitingApproval
                ) && app
                    .task()
                    .cancel_task_for_owner(
                        actor.user_id(),
                        task.task_id.0.to_string(),
                        "canceled by user via team web".into(),
                    )
                    .await
                    .is_ok()
                {
                    canceled_tasks += 1;
                }
            }
        }
        Ok::<_, anyhow::Error>(serde_json::json!({
            "session_id": id.to_string(),
            "cancelled": cooperative_cancel || aborted_in_flight || canceled_tasks > 0,
            "cooperative_cancel": cooperative_cancel,
            "aborted_in_flight": aborted_in_flight,
            "canceled_tasks": canceled_tasks,
        }))
    }
    .await;
    match result {
        Ok(value) => Json(value).into_response(),
        Err(err) => error_response(err),
    }
}

async fn get_pending_interaction(
    State(ingress): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Path(id): Path<uuid::Uuid>,
) -> Response {
    let result = async {
        let resources = TeamResourceService::new(std::sync::Arc::new(store(&ingress)?.clone()));
        resources.check_actor(&actor).await?;
        let app = ingress.governance_app.as_ref().ok_or_else(|| anyhow::anyhow!("session.unavailable"))?;
        let pending = app.pending_turn_interaction(&SessionId(id), actor.user_id()).await?;
        let interaction = pending.map(|pending| -> Result<_> {
            Ok(serde_json::json!({
                "interaction_id": pending.interaction_id.0,
                "session_id": pending.binding.session_id.0,
                "task_id": pending.binding.task_id.0,
                "turn_id": pending.binding.turn_id,
                "tool_call_id": pending.binding.tool_call_id,
                "kind": pending.kind,
                "state": pending.state,
                "revision": pending.revision,
                "expires_at": pending.expires_at.format(&Rfc3339)?,
                "payload": pending.payload,
            }))
        }).transpose()?;
        Ok(serde_json::json!({"interaction": interaction}))
    }.await;
    match result {
        Ok(value) => Json(value).into_response(),
        Err(error) => error_response(error),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ResolveInteractionBody {
    expected_revision: u64,
    decision: InteractionDecision,
}

async fn resolve_interaction(
    State(ingress): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Path((id, interaction_id)): Path<(uuid::Uuid, uuid::Uuid)>,
    Json(body): Json<ResolveInteractionBody>,
) -> Response {
    let result = async {
        let resources = TeamResourceService::new(std::sync::Arc::new(store(&ingress)?.clone()));
        resources.check_actor(&actor).await?;
        let app = ingress.governance_app.as_ref().ok_or_else(|| anyhow::anyhow!("session.unavailable"))?;
        app.resolve_turn_interaction(&SessionId(id), actor.user_id(), &InteractionId(interaction_id),
            body.expected_revision, body.decision).await
    }.await;
    match result {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => error_response(error),
    }
}

async fn subagent_operator(
    ingress: &TeamIngress,
    actor: &ActorContext,
    token: &crate::team_auth::TeamTokenHash,
    session: &SessionId,
) -> Result<zen_agent_app::ZenAgentApp> {
    let store = store(ingress)?;
    token.require_current(store, actor).await?;
    let resources = TeamResourceService::new(std::sync::Arc::new(store.clone()));
    anyhow::ensure!(resources.get_session(actor, session).await?.is_some(),
        "subagent.not_found_or_forbidden");
    ingress.governance_app.clone().ok_or_else(|| anyhow::anyhow!("session.unavailable"))
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum SubagentPlanDecision {
    Approve,
    Reject,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReviewSubagentPlanBody {
    decision: SubagentPlanDecision,
    operator_reason: String,
}

async fn review_subagent_plan(
    State(ingress): State<TeamIngress>, Extension(actor): Extension<ActorContext>,
    Extension(token): Extension<crate::team_auth::TeamTokenHash>,
    Path((id, plan_id)): Path<(uuid::Uuid, uuid::Uuid)>,
    Json(body): Json<ReviewSubagentPlanBody>,
) -> Response {
    let result = async {
        let session = SessionId(id);
        let app = subagent_operator(&ingress, &actor, &token, &session).await?;
        anyhow::ensure!(app.subagent_config().enabled, "subagent.disabled");
        let decision = match body.decision {
            SubagentPlanDecision::Approve => zen_agent_domain::DelegatedTaskPlanDecision::Approve,
            SubagentPlanDecision::Reject => zen_agent_domain::DelegatedTaskPlanDecision::Reject,
        };
        let plan = app.review_subagent_plan(zen_agent_ports::ReviewDelegatedPlan {
            plan_id: zen_agent_domain::DelegatedTaskPlanId(plan_id), session_id: session,
            owner_id: actor.user_id().0, decision,
            review_reason: body.operator_reason, now: OffsetDateTime::now_utc(),
        }).await?;
        Ok(Json(serde_json::json!({"plan_id":plan.plan_id, "state":plan.state,
            "parent_task_id":plan.parent_task_id, "child_task_id":plan.child_task_id})))
    }.await;
    result.map_or_else(error_response, IntoResponse::into_response)
}

async fn list_subagents(
    State(ingress): State<TeamIngress>, Extension(actor): Extension<ActorContext>,
    Extension(token): Extension<crate::team_auth::TeamTokenHash>,
    Path((id, task_id)): Path<(uuid::Uuid, uuid::Uuid)>,
) -> Response {
    let result = async {
        let session = SessionId(id);
        let app = subagent_operator(&ingress, &actor, &token, &session).await?;
        let list = app.list_subagents(actor.user_id(), session, zen_agent_domain::TaskId(task_id)).await?;
        Ok(Json(serde_json::json!({"children":list.children, "used_slots":list.used_slots,
            "max_children":app.subagent_config().max_children, "next_cursor":list.next_cursor})))
    }.await;
    result.map_or_else(error_response, IntoResponse::into_response)
}

async fn cancel_subagent(
    State(ingress): State<TeamIngress>, Extension(actor): Extension<ActorContext>,
    Extension(token): Extension<crate::team_auth::TeamTokenHash>,
    Path((id, task_id, child_id)): Path<(uuid::Uuid, uuid::Uuid, uuid::Uuid)>,
) -> Response {
    let result = async {
        let session = SessionId(id);
        let app = subagent_operator(&ingress, &actor, &token, &session).await?;
        let state = app.cancel_subagent(actor.user_id(), session, zen_agent_domain::TaskId(task_id),
            zen_agent_domain::TaskId(child_id)).await?;
        Ok(Json(serde_json::json!({"state":state})))
    }.await;
    result.map_or_else(error_response, IntoResponse::into_response)
}

#[derive(Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum InteractionCapability {
    Question,
    PlanReview,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SubmitPromptBody {
    prompt_text: String,
    #[serde(default)]
    turn_id: Option<String>,
    #[serde(default)]
    skill_names: Vec<String>,
    #[serde(default)]
    model_profile_id: Option<String>,
    #[serde(default)]
    async_mode: bool,
    #[serde(default)]
    interaction_capabilities: Vec<InteractionCapability>,
    #[serde(default)]
    subagent_preset: Option<String>,
}

async fn submit_prompt(
    State(ingress): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Path(id): Path<uuid::Uuid>,
    Json(body): Json<SubmitPromptBody>,
) -> Response {
    let async_mode = body.async_mode;
    let result = async {
        anyhow::ensure!(
            !body.prompt_text.trim().is_empty() && body.prompt_text.len() <= 32 * 1024,
            "session.invalid_prompt"
        );
        let store = store(&ingress)?;
        let resources = TeamResourceService::new(std::sync::Arc::new(store.clone()));
        resources.check_actor(&actor).await?;
        let session_id = SessionId(id);
        let session_record = resources
            .get_session(&actor, &session_id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("session.not_found"))?;

        anyhow::ensure!(!store.interaction_reserves_session(&session_id).await?, "turn.session_busy");
        let app = ingress
            .governance_app
            .clone()
            .ok_or_else(|| anyhow::anyhow!("session.unavailable"))?;
        let capabilities = body.interaction_capabilities.into_iter().map(|capability| match capability {
            InteractionCapability::Question => InteractionKind::Question,
            InteractionCapability::PlanReview => InteractionKind::PlanReview,
        }).collect();
        let trusted = TrustedIngressContext::remote_http().with_actor(actor)?.with_interaction_capabilities(capabilities);
        let trusted = match body.subagent_preset.as_deref() {
            None => trusted,
            Some("readonly") => {
                anyhow::ensure!(app.subagent_config().enabled, "subagent.disabled");
                trusted.with_readonly_subagents()?
            }
            Some("web_research")=>{
                anyhow::ensure!(app.subagent_config().enabled && app.subagent_config().research_enabled,"subagent.disabled");
                trusted.with_web_research_subagents()?
            }
            Some(_) => anyhow::bail!("subagent.invalid_preset"),
        };
        let turn_id = body
            .turn_id
            .map(|t| t.trim().to_owned())
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let skill_names = body.skill_names;
        let prompt_text = body.prompt_text;
        let session_str = session_id.0.to_string();
        let requested_profile_id = body
            .model_profile_id
            .map(|p| p.trim().to_owned())
            .filter(|p| !p.is_empty());
        if let Some(ref pid) = requested_profile_id {
            let known = ingress
                .provider_state
                .as_ref()
                .is_some_and(|ps| ps.has_scoped_model(&format!("profile:{pid}")));
            anyhow::ensure!(known, "session.unknown_model_profile");
        }
        let route_scope = zen_agent_ports::ModelRouteScope {
            session_id: Some(session_str.clone()),
            project_id: session_record.project_id.map(|p| p.0.to_string()),
            profile_id: requested_profile_id,
        };

        let active_map = ingress.active_prompt_tasks.clone();
        let turn_id_for_task = turn_id.clone();
        let turn_id_for_insert = turn_id.clone();
        let session_for_task = session_str.clone();
        let (registered_tx, registered_rx) = tokio::sync::oneshot::channel::<()>();
        let handle = tokio::spawn(async move {
            let _ = registered_rx.await;
            let outcome = zen_agent_ports::with_model_route_scope(
                route_scope,
                app.session().submit_prompt_from_ingress(
                    SubmitPromptInput {
                        session_id: session_for_task.clone(),
                        turn_id: Some(turn_id_for_task.clone()),
                        prompt_text,
                        skill_names,
                    },
                    trusted,
                ),
            )
            .await;
            let mut guard = active_map.lock().await;
            if let Some(turns) = guard.get_mut(&id) {
                turns.remove(&turn_id_for_task);
                if turns.is_empty() {
                    guard.remove(&id);
                }
            }
            drop(guard);
            if let Err(ref err) = outcome {
                tracing::warn!(
                    session_id = %session_for_task,
                    reason_code = "web.prompt.execution_failed",
                    error = %err,
                    "web prompt execution returned error"
                );
            }
            outcome
        });
        ingress
            .active_prompt_tasks
            .lock()
            .await
            .entry(id)
            .or_default()
            .insert(turn_id_for_insert, handle.abort_handle());
        let _ = registered_tx.send(());

        if async_mode {
            return Ok::<_, anyhow::Error>((
                StatusCode::ACCEPTED,
                serde_json::json!({
                    "accepted": true,
                    "session_id": session_str,
                    "turn_id": turn_id,
                }),
            ));
        }

        let reply = handle
            .await
            .map_err(|_| anyhow::anyhow!("session.unavailable"))??;

        Ok::<_, anyhow::Error>((
            StatusCode::OK,
            serde_json::json!({
                "session_id": reply.session_id,
                "turn_id": reply.turn_id,
                "task_id": reply.task_id,
                "task_lifecycle_state": reply.task_lifecycle_state,
                "lifecycle_state": reply.lifecycle_state,
                "assistant_text": reply.assistant_text,
                "approval_request_id": reply.approval_request_id,
                "approval_request_state": reply.approval_request_state,
            }),
        ))
    }
    .await;

    match result {
        Ok((status, value)) => (status, Json(value)).into_response(),
        Err(err) => error_response(err),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DecideApprovalBody {
    decision: String,
    #[serde(default)]
    scope: Option<String>,
    #[serde(default)]
    note: Option<String>,
    #[serde(default)]
    expected_updated_at: Option<String>,
}

fn parse_decision(raw: &str) -> Result<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "approve" => Ok("approve"),
        "deny" => Ok("deny"),
        _ => anyhow::bail!("approval.invalid_decision"),
    }
}

fn parse_scope(raw: Option<&str>) -> Result<Option<ApprovalScope>> {
    let Some(value) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    match value.to_ascii_lowercase().as_str() {
        "once" => Ok(Some(ApprovalScope::Once)),
        "session" => Ok(Some(ApprovalScope::Session)),
        "exact_rule" => Ok(Some(ApprovalScope::ExactRule)),
        _ => anyhow::bail!("approval.invalid_scope"),
    }
}

async fn decide_approval(
    State(ingress): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Path((id, req_id)): Path<(uuid::Uuid, String)>,
    Json(body): Json<DecideApprovalBody>,
) -> Response {
    let result = async {
        let store = store(&ingress)?;
        let resources = TeamResourceService::new(std::sync::Arc::new(store.clone()));
        resources.check_actor(&actor).await?;

        let parsed_req = ScopedApprovalRequestId::parse(req_id.trim())
            .map_err(|_| anyhow::anyhow!("approval.invalid_request_id"))?;
        let decision = parse_decision(&body.decision)?;
        let requested_scope = parse_scope(body.scope.as_deref())?;
        let expected_updated_at = body
            .expected_updated_at
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|raw| {
                OffsetDateTime::parse(raw, &Rfc3339)
                    .map_err(|_| anyhow::anyhow!("approval.invalid_timestamp"))
            })
            .transpose()?;
        let raw_note = body.note.unwrap_or_default();
        let trimmed_note = raw_note.trim();
        let note = if trimmed_note.is_empty() {
            "Web workbench".to_owned()
        } else {
            trimmed_note.to_owned()
        };
        anyhow::ensure!(
            (1..=1024).contains(&note.len()) && !note.chars().any(char::is_control),
            "approval.invalid_note"
        );

        let authority = store
            .v0200_approval_authority_store(max_ttl_policy()?)
            .await
            .map_err(|_| anyhow::anyhow!("session.unavailable"))?;
        let request = authority
            .get_scoped_request(&parsed_req)
            .await?
            .ok_or_else(|| anyhow::anyhow!("approval.not_found"))?;
        let session_id = SessionId(id);
        anyhow::ensure!(request.session_id == session_id, "approval.not_found");

        let is_owner = store
            .get_session_for_owner(&actor.user_id(), &session_id)
            .await?
            .is_some();
        if !is_owner {
            anyhow::ensure!(
                request.approver_route == ApproverRoute::ProjectMaintainer,
                "approval.not_found"
            );
            if let Some(project_id) = request.target_project_id {
                anyhow::ensure!(
                    store
                        .project_role(&project_id, &actor.user_id())
                        .await?
                        .is_some(),
                    "approval.not_found"
                );
            } else {
                anyhow::bail!("approval.not_found");
            }
        }

        let app = ingress
            .governance_app
            .clone()
            .ok_or_else(|| anyhow::anyhow!("session.unavailable"))?;
        let trusted = TrustedIngressContext::remote_http().with_actor(actor)?;
        let req_str = parsed_req.to_string();

        let reply = tokio::spawn(async move {
            let outcome = app
                .task()
                .respond_approval_from_ingress(
                    req_str.clone(),
                    decision.to_owned(),
                    note,
                    RespondApprovalOptions {
                        expected_updated_at,
                        remember_for_profile: false,
                        requested_scope,
                        session_id: None,
                        turn_id: None,
                        tool_call_id: None,
                        request_id: None,
                    },
                    trusted,
                )
                .await;
            if let Err(ref err) = outcome {
                tracing::warn!(
                    approval_request_id = %req_str,
                    reason_code = "web.approval.continuation_failed",
                    error = %err,
                    "web approval decision ended with error"
                );
            }
            outcome
        })
        .await
        .map_err(|_| anyhow::anyhow!("session.unavailable"))??;

        Ok::<_, anyhow::Error>(serde_json::json!({
            "approval_request_id": reply.approval_request_id,
            "approval_state": reply.approval_state,
            "effective_scope": reply.effective_scope.as_str(),
            "task_id": reply.task_id,
            "task_lifecycle_state": reply.task_lifecycle_state,
            "session_id": reply.session_id,
            "turn_id": reply.turn_id,
        }))
    }
    .await;

    match result {
        Ok(value) => Json(value).into_response(),
        Err(err) => error_response(err),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SaveArtifactBody {
    logical_path: String,
    #[serde(default)]
    expected_version: Option<u64>,
}

async fn save_session_artifact(
    State(ingress): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Path((id, artifact_id)): Path<(uuid::Uuid, String)>,
    Json(body): Json<SaveArtifactBody>,
) -> Response {
    let result = async {
        let workspace_service = ingress
            .workspace_files
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("session.unavailable"))?;
        workspace_service
            .save_artifact(
                &actor,
                &SessionId(id),
                WorkspaceSaveInput {
                    artifact_id: Some(artifact_id),
                    source_path: None,
                    logical_path: body.logical_path,
                    expected_version: body.expected_version,
                },
            )
            .await
    }
    .await;

    match result {
        Ok(outcome) => {
            if outcome.conflict.is_some() {
                (
                    StatusCode::CONFLICT,
                    Json(serde_json::json!({
                        "error": "workspace.version_conflict",
                        "artifact": outcome.artifact,
                    })),
                )
                    .into_response()
            } else {
                (StatusCode::CREATED, Json(outcome)).into_response()
            }
        }
        Err(err) => error_response(err),
    }
}
