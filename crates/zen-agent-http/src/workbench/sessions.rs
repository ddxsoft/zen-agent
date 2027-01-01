use std::collections::{HashMap, HashSet};

use axum::{
    extract::{
        rejection::{PathRejection, QueryRejection},
        Extension, Path, Query, State,
    },
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;
use zen_agent_app::{
    build_bootstrap_workspace, CancelTurnInput, CancelTurnOutcome, GetSessionSkillStateRequest,
    StartSessionInput, SubmitPromptInput, TrustedIngressContext,
};
use zen_agent_domain::{InteractionKind, SessionId, SessionSkillName, TaskLifecycleState};

use super::{
    error::{WorkbenchApiError, WorkbenchJson, WorkbenchOptionalJson},
    WorkbenchState,
};

const WORKBENCH_SCHEMA_VERSION: &str = "zen.workbench/v1";
const MAX_SESSIONS_LIMIT: usize = 100;
const MAX_TRANSCRIPT_LIMIT: usize = 500;
const MAX_PROMPT_BYTES: usize = 64 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CreateSessionBody {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    workspace_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PlanModeBody {
    enabled: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SubmitTurnBody {
    prompt: String,
    #[serde(default)]
    turn_id: Option<String>,
    #[serde(default)]
    skill_names: Vec<String>,
    #[serde(default)]
    interaction_capabilities: Vec<String>,
    #[serde(default)]
    subagent_preset: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CancelTurnBody {
    #[serde(default)]
    reason: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EmptyBody {}

fn parse_query(
    params: Vec<(String, String)>,
    allowed: &[&str],
) -> Result<HashMap<String, String>, WorkbenchApiError> {
    let mut map = HashMap::new();
    for (key, value) in params {
        if !allowed.contains(&key.as_str()) || map.insert(key, value).is_some() {
            return Err(WorkbenchApiError::invalid_input());
        }
    }
    Ok(map)
}

fn parse_limit(
    query: &HashMap<String, String>,
    default: usize,
    max: usize,
) -> Result<usize, WorkbenchApiError> {
    match query.get("limit") {
        None => Ok(default),
        Some(raw) => raw
            .parse::<usize>()
            .ok()
            .filter(|limit| (1..=max).contains(limit))
            .ok_or_else(WorkbenchApiError::invalid_input),
    }
}

fn parse_session_id(raw: &str) -> Result<Uuid, WorkbenchApiError> {
    Uuid::parse_str(raw).map_err(|_| WorkbenchApiError::not_found())
}

pub(crate) fn map_app_error(error: impl std::fmt::Display) -> WorkbenchApiError {
    let message = error.to_string();
    if message == "web.approval_changed" {
        WorkbenchApiError::new(
            StatusCode::CONFLICT,
            "web.approval_changed",
            "The web request no longer matches its approval. Start a new request.",
            false,
        )
    } else if message == "web.approval_expired" {
        WorkbenchApiError::new(
            StatusCode::CONFLICT,
            "web.approval_expired",
            "Approval for this web request has expired. Start a new request.",
            false,
        )
    } else if message.contains("prompt.turn_busy") {
        WorkbenchApiError::session_busy()
    } else if message.contains("session_turn_mismatch")
        || message.contains("not found")
        || message.contains("not_found")
    {
        WorkbenchApiError::not_found()
    } else if message.contains("conflict") {
        WorkbenchApiError::conflict("workbench resource conflict")
    } else if message.contains("invalid")
        || message.contains("must_be_absolute")
        || message.contains("outside_authorization")
    {
        WorkbenchApiError::invalid_input()
    } else {
        tracing::warn!(reason = %message, "workbench application operation failed");
        WorkbenchApiError::unavailable()
    }
}

async fn active_stage(state: &WorkbenchState, session_id: &str) -> Option<String> {
    state
        .app
        .extensions()
        .get_session_skill_state(GetSessionSkillStateRequest {
            session_id: session_id.to_owned(),
        })
        .await
        .ok()
        .and_then(|snapshot| snapshot.active_stage().map(str::to_owned))
}

fn session_is_busy(latest_task_lifecycle_state: Option<&str>) -> bool {
    use TaskLifecycleState::*;
    [
        Queued,
        Planned,
        Executing,
        WaitingTool,
        WaitingApproval,
        WaitingInteraction,
    ]
    .iter()
    .any(|state| Some(state.as_str()) == latest_task_lifecycle_state)
}

struct ActiveTurnGuard {
    state: WorkbenchState,
    session_id: String,
}

impl Drop for ActiveTurnGuard {
    fn drop(&mut self) {
        self.state
            .active_turns
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&self.session_id);
    }
}

fn query_or_invalid(
    query: Result<Query<Vec<(String, String)>>, QueryRejection>,
) -> Result<Query<Vec<(String, String)>>, WorkbenchApiError> {
    query.map_err(|_| WorkbenchApiError::invalid_input())
}

fn path_or_invalid<T>(path: Result<Path<T>, PathRejection>) -> Result<Path<T>, WorkbenchApiError> {
    path.map_err(|_| WorkbenchApiError::invalid_input())
}

fn require_session_value<T>(session: Option<T>) -> Result<T, WorkbenchApiError> {
    session.ok_or_else(WorkbenchApiError::not_found)
}

pub(crate) async fn require_session(
    state: &WorkbenchState,
    session_id: &str,
) -> Result<(Uuid, zen_agent_app::SessionRuntimeSnapshot), WorkbenchApiError> {
    let uuid = parse_session_id(session_id)?;
    let snapshot = state
        .app
        .session()
        .get_session(uuid.to_string())
        .await
        .map_err(map_app_error)?;
    Ok((uuid, require_session_value(snapshot)?))
}

// Explicit allowlist. The internal view also carries revisions, timing,
// calibration and task details outside the Workbench contract.
#[derive(serde::Serialize)]
pub(crate) struct SessionContext {
    state: &'static str,
    estimated_input_units: Option<u32>,
    actual_input_tokens: Option<u32>,
    hard_input_limit_units: Option<u32>,
    source_units: Option<std::collections::BTreeMap<String, u32>>,
    drop_reasons: Vec<zen_agent_domain::ContextDropCount>,
    saved_units: Option<i64>,
    constraint_coverage: Option<zen_agent_domain::ConstraintCoverage>,
}

pub(crate) async fn context(
    State(state): State<WorkbenchState>,
    Extension(ingress): Extension<TrustedIngressContext>,
    path: Result<Path<String>, PathRejection>,
    query: Result<Query<Vec<(String, String)>>, QueryRejection>,
) -> Result<Json<SessionContext>, WorkbenchApiError> {
    if !state.session_context_read {
        return Err(WorkbenchApiError::not_found());
    }
    let Path(id) = path_or_invalid(path)?;
    let Query(params) = query_or_invalid(query)?;
    if !params.is_empty() {
        return Err(WorkbenchApiError::invalid_input());
    }
    let session = SessionId(parse_session_id(&id)?);
    let attempt = require_session_value(
        state
            .app
            .session()
            .local_context_attempt(&session, &ingress)
            .await
            .map_err(|_| WorkbenchApiError::unavailable())?,
    )?;
    let state = match &attempt {
        Some(view) if view.is_complete() => "available",
        Some(_) => "partial",
        None => "unavailable",
    };
    let view = attempt.unwrap_or_default();
    Ok(Json(SessionContext {
        state,
        estimated_input_units: view.estimated_input_units,
        actual_input_tokens: view.actual_input_tokens,
        hard_input_limit_units: view.hard_input_limit_units,
        source_units: view.source_units,
        drop_reasons: view.drop_reasons,
        saved_units: view.saved_units,
        constraint_coverage: view.constraint_coverage,
    }))
}

pub(crate) async fn capabilities(State(state): State<WorkbenchState>) -> Json<Value> {
    let shell_async = state.app.supports_shell_async().await;
    let mcp_write = state.app.supports_mcp_write().await;
    let mcp_remote_write = state.app.supports_mcp_remote_write();
    let mcp_controls = state.app.supports_mcp_controls();
    Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "edition": "personal",
        "workspace_id": build_bootstrap_workspace().0,
        "listen_address": state.listen_address.to_string(),
        "features": {
            "session_context_read": state.session_context_read,
            "fixed_program": true,
            "execpolicy": true,
            "output_artifacts": true,
            "skill_stages": true,
            "plan_mode": true,
            "sse_events": true,
            "shell_async": shell_async,
            "mcp_write": mcp_write,
            "mcp_remote_write": mcp_remote_write,
            "mcp_controls": mcp_controls,
            "provider_control": state.provider_control.is_some(),
            "provider_config_write": state.provider_control.is_some(),
            "web_search_config": state.web_search_control.is_some(),
            "zenkb_config": state.zenkb_control.is_some(),
            "skills_config_write": state.skills_control.is_some(),
            "mcp_config_write": state.mcp_config_control.is_some(),
            "workspace_files": true,
            "memories": true,
        },
        "max_sse_connections": state.max_sse_connections,
    }))
}

pub(crate) async fn create(
    State(state): State<WorkbenchState>,
    WorkbenchJson(body): WorkbenchJson<CreateSessionBody>,
) -> Result<Response, WorkbenchApiError> {
    if let Some(title) = &body.title {
        if title.trim().is_empty() || title.len() > 200 || title.chars().any(char::is_control) {
            return Err(WorkbenchApiError::invalid_input());
        }
    }
    if let Some(workspace_id) = &body.workspace_id {
        if workspace_id != &build_bootstrap_workspace().0 {
            return Err(WorkbenchApiError::invalid_input());
        }
    }
    let snapshot = state
        .app
        .session()
        .start_session_with_input(StartSessionInput::default())
        .await
        .map_err(map_app_error)?;
    if let Some(title) = &body.title {
        let mut titles = state
            .session_titles
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if titles.len() >= 1024 && !titles.contains_key(&snapshot.session_id) {
            if let Some(evict) = titles.keys().next().cloned() {
                titles.remove(&evict);
            }
        }
        titles.insert(snapshot.session_id.clone(), title.clone());
    }
    let title = state
        .session_titles
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&snapshot.session_id)
        .cloned();
    let body = json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "session_id": snapshot.session_id,
        "title": title,
        "workspace_id": snapshot.workspace_id,
        "lifecycle_state": snapshot.lifecycle_state,
        "plan_mode": false,
        "runtime_event_count": snapshot.runtime_event_count,
        "last_event_type": snapshot.last_event_type,
    });
    Ok((StatusCode::CREATED, Json(body)).into_response())
}

pub(crate) async fn list(
    State(state): State<WorkbenchState>,
    query: Result<Query<Vec<(String, String)>>, QueryRejection>,
) -> Result<Json<Value>, WorkbenchApiError> {
    let Query(query) = query_or_invalid(query)?;
    let query = parse_query(query, &["limit"])?;
    let limit = parse_limit(&query, 50, MAX_SESSIONS_LIMIT)?;
    let snapshot = state
        .app
        .session()
        .list_sessions(limit, None)
        .await
        .map_err(map_app_error)?;
    let mut items = Vec::with_capacity(snapshot.items.len());
    for item in snapshot.items {
        let session_uuid = parse_session_id(&item.session_id).ok();
        let detail = state
            .app
            .session()
            .get_session(item.session_id.clone())
            .await
            .map_err(map_app_error)?;
        let plan_mode = match session_uuid {
            Some(uuid) => state
                .app
                .is_session_plan_mode(&SessionId(uuid))
                .await
                .map_err(map_app_error)?,
            None => false,
        };
        let active_stage = active_stage(&state, &item.session_id).await;
        let title = state
            .session_titles
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&item.session_id)
            .cloned()
            .unwrap_or(item.title_summary);
        items.push(json!({
            "session_id": item.session_id,
            "title": title,
            "lifecycle_state": item.lifecycle_state,
            "workspace_id": item.workspace_id,
            "plan_mode": plan_mode,
            "active_stage": active_stage,
            "runtime_event_count": item.runtime_event_count,
            "last_event_type": item.last_event_type,
            "last_activity_at": item.last_activity_at,
            "latest_approval_request_id": detail
                .as_ref()
                .and_then(|detail| detail.latest_approval_request_id.clone()),
            "latest_approval_request_state": detail
                .as_ref()
                .and_then(|detail| detail.latest_approval_request_state.clone()),
        }));
    }
    Ok(Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "items": items,
    })))
}

pub(crate) async fn get(
    State(state): State<WorkbenchState>,
    path: Result<Path<String>, PathRejection>,
) -> Result<Json<Value>, WorkbenchApiError> {
    let Path(session_id) = path_or_invalid(path)?;
    let (uuid, snapshot) = require_session(&state, &session_id).await?;
    let plan_mode = state
        .app
        .is_session_plan_mode(&SessionId(uuid))
        .await
        .map_err(map_app_error)?;
    let active_stage = active_stage(&state, &uuid.to_string()).await;
    let title = state
        .session_titles
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&snapshot.session_id)
        .cloned();
    Ok(Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "session_id": snapshot.session_id,
        "title": title,
        "lifecycle_state": snapshot.lifecycle_state,
        "workspace_id": snapshot.workspace_id,
        "plan_mode": plan_mode,
        "active_stage": active_stage,
        "runtime_event_count": snapshot.runtime_event_count,
        "last_event_type": snapshot.last_event_type,
        "latest_task_id": snapshot.latest_task_id,
        "latest_task_lifecycle_state": snapshot.latest_task_lifecycle_state,
        "latest_approval_request_id": snapshot.latest_approval_request_id,
        "latest_approval_request_state": snapshot.latest_approval_request_state,
    })))
}

pub(crate) async fn transcript(
    State(state): State<WorkbenchState>,
    path: Result<Path<String>, PathRejection>,
    query: Result<Query<Vec<(String, String)>>, QueryRejection>,
) -> Result<Json<Value>, WorkbenchApiError> {
    let Path(session_id) = path_or_invalid(path)?;
    let Query(query) = query_or_invalid(query)?;
    let query = parse_query(query, &["limit"])?;
    let limit = parse_limit(&query, 200, MAX_TRANSCRIPT_LIMIT)?;
    let (uuid, _) = require_session(&state, &session_id).await?;
    let snapshot = state
        .app
        .session()
        .get_session_transcript(uuid.to_string())
        .await
        .map_err(map_app_error)?;
    let runtime_event_count = snapshot.runtime_event_count;
    let mut items = snapshot
        .items
        .into_iter()
        .map(|item| {
            json!({
                "sequence_no": item.sequence_no,
                "role": item.role,
                "text": item.text,
                "source_event_type": item.source_event_type,
                "recorded_at": item.recorded_at,
            })
        })
        .collect::<Vec<_>>();
    if items.len() > limit {
        items = items.split_off(items.len() - limit);
    }
    Ok(Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "session_id": snapshot.session_id,
        "items": items,
        "runtime_event_count": runtime_event_count,
        "latest_sequence_no": runtime_event_count,
        "last_event_type": snapshot.last_event_type,
    })))
}

pub(crate) async fn submit_turn(
    State(state): State<WorkbenchState>,
    path: Result<Path<String>, PathRejection>,
    Extension(ingress): Extension<TrustedIngressContext>,
    WorkbenchJson(body): WorkbenchJson<SubmitTurnBody>,
) -> Result<Response, WorkbenchApiError> {
    if state.shutdown.is_cancelled() {
        return Err(WorkbenchApiError::unavailable());
    }
    let Path(session_id) = path_or_invalid(path)?;
    if body.prompt.trim().is_empty() || body.prompt.len() > MAX_PROMPT_BYTES {
        return Err(WorkbenchApiError::invalid_input());
    }
    if body.skill_names.len() > 32 {
        return Err(WorkbenchApiError::invalid_input());
    }
    let mut skill_names = Vec::with_capacity(body.skill_names.len());
    let mut seen_skills = HashSet::new();
    for raw_name in &body.skill_names {
        let parsed = SessionSkillName::new(raw_name.clone())
            .map_err(|_| WorkbenchApiError::invalid_input())?;
        if !seen_skills.insert(parsed.as_str().to_owned()) {
            return Err(WorkbenchApiError::invalid_input());
        }
        skill_names.push(parsed.as_str().to_owned());
    }
    if body.subagent_preset.is_some() {
        let subagents = state.app.subagent_config();
        if !subagents.enabled
            || (body.subagent_preset.as_deref() == Some("web_research")
                && !subagents.research_enabled)
        {
            return Err(WorkbenchApiError::invalid_input());
        }
    }
    let mut ingress = match body.subagent_preset.as_deref() {
        None => ingress,
        Some("readonly") => ingress
            .with_readonly_subagents()
            .map_err(|_| WorkbenchApiError::invalid_input())?,
        Some("web_research") => ingress
            .with_web_research_subagents()
            .map_err(|_| WorkbenchApiError::invalid_input())?,
        Some(_) => return Err(WorkbenchApiError::invalid_input()),
    };
    if body.interaction_capabilities.len() > 8 {
        return Err(WorkbenchApiError::invalid_input());
    }
    let mut capabilities = Vec::with_capacity(body.interaction_capabilities.len());
    let mut seen_capabilities = HashSet::new();
    for capability in &body.interaction_capabilities {
        if !seen_capabilities.insert(capability.as_str()) {
            return Err(WorkbenchApiError::invalid_input());
        }
        match capability.as_str() {
            "question" => capabilities.push(InteractionKind::Question),
            "plan_review" => capabilities.push(InteractionKind::PlanReview),
            _ => return Err(WorkbenchApiError::invalid_input()),
        }
    }
    ingress = ingress.with_interaction_capabilities(capabilities);
    let turn_id = match body.turn_id {
        Some(raw) => {
            let parsed = Uuid::parse_str(&raw).map_err(|_| WorkbenchApiError::invalid_input())?;
            if parsed.is_nil() || parsed.get_version() != Some(uuid::Version::Random) {
                return Err(WorkbenchApiError::invalid_input());
            }
            parsed.to_string()
        }
        None => Uuid::new_v4().to_string(),
    };
    let (uuid, snapshot) = require_session(&state, &session_id).await?;
    if snapshot.lifecycle_state == zen_agent_domain::SessionLifecycleState::Interrupted.as_str() {
        return Err(WorkbenchApiError::conflict("session is interrupted"));
    }
    if session_is_busy(snapshot.latest_task_lifecycle_state.as_deref()) {
        return Err(WorkbenchApiError::session_busy());
    }
    let canonical_session_id = uuid.to_string();
    {
        let mut active = state
            .active_turns
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !active.insert(canonical_session_id.clone()) {
            return Err(WorkbenchApiError::session_busy());
        }
    }
    let input = SubmitPromptInput {
        session_id: canonical_session_id.clone(),
        turn_id: Some(turn_id.clone()),
        prompt_text: body.prompt,
        skill_names,
    };
    let guard = ActiveTurnGuard {
        state: state.clone(),
        session_id: canonical_session_id.clone(),
    };
    if state.shutdown.is_cancelled() {
        return Err(WorkbenchApiError::unavailable());
    }
    let abort_key = format!("turn:{canonical_session_id}:{turn_id}:{}", Uuid::new_v4());
    let abort_guard = state.reserve_abort(abort_key.clone());
    let (admitted_tx, admitted_rx) =
        tokio::sync::oneshot::channel::<Result<String, WorkbenchApiError>>();
    let app = state.app.clone();
    let session_id_for_task = canonical_session_id.clone();
    let handle = state.tasks.spawn(async move {
        let _guard = guard;
        let _abort_guard = abort_guard;
        let admitted = match app
            .admit_workbench_prompt_from_ingress(input, ingress)
            .await
        {
            Ok(admitted) => admitted,
            Err(error) => {
                let _ = admitted_tx.send(Err(map_app_error(error)));
                return;
            }
        };
        let admitted_turn_id = admitted.turn_id().to_owned();
        let _ = admitted_tx.send(Ok(admitted_turn_id));
        if let Err(error) = app.execute_admitted_workbench_prompt(admitted).await {
            tracing::warn!(
                session_id = %session_id_for_task,
                error = %error,
                "local workbench turn failed"
            );
        }
    });
    state.bind_abort(&abort_key, handle.abort_handle());
    let turn_id = admitted_rx
        .await
        .map_err(|_| WorkbenchApiError::unavailable())??;
    let body = json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "session_id": canonical_session_id,
        "turn_id": turn_id,
        "status": "accepted",
        "events_url": format!("/api/workbench/v1/sessions/{canonical_session_id}/events"),
    });
    Ok((StatusCode::ACCEPTED, Json(body)).into_response())
}

pub(crate) async fn cancel_turn(
    State(state): State<WorkbenchState>,
    path: Result<Path<(String, String)>, PathRejection>,
    WorkbenchOptionalJson(body): WorkbenchOptionalJson<CancelTurnBody>,
) -> Result<Json<Value>, WorkbenchApiError> {
    let Path((session_id, turn_id)) = path_or_invalid(path)?;
    let (uuid, _) = require_session(&state, &session_id).await?;
    let turn_uuid = Uuid::parse_str(&turn_id).map_err(|_| WorkbenchApiError::invalid_input())?;
    let reason = body
        .and_then(|body| body.reason)
        .unwrap_or_else(|| "operator request".to_owned());
    if reason.trim().is_empty() || reason.len() > 512 || reason.chars().any(char::is_control) {
        return Err(WorkbenchApiError::invalid_input());
    }
    let canonical_session_id = uuid.to_string();
    let canonical_turn_id = turn_uuid.to_string();
    let result = state
        .app
        .session()
        .cancel_turn(CancelTurnInput {
            session_id: canonical_session_id.clone(),
            turn_id: canonical_turn_id.clone(),
            reason,
            request_id: Uuid::new_v4().to_string(),
        })
        .await
        .map_err(map_app_error)?;
    let outcome = match result.outcome {
        CancelTurnOutcome::Accepted => "accepted",
        CancelTurnOutcome::AlreadyCancelling => "already_cancelling",
        CancelTurnOutcome::AlreadyTerminal => "already_terminal",
        CancelTurnOutcome::NotFound => "not_found",
    };
    Ok(Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "session_id": canonical_session_id,
        "turn_id": canonical_turn_id,
        "outcome": outcome,
        "terminal_state": result.terminal_state,
        "last_event_sequence": result.last_event_sequence,
    })))
}

pub(crate) async fn interrupt_session(
    State(state): State<WorkbenchState>,
    path: Result<Path<String>, PathRejection>,
    WorkbenchOptionalJson(body): WorkbenchOptionalJson<EmptyBody>,
) -> Result<Json<Value>, WorkbenchApiError> {
    let Path(session_id) = path_or_invalid(path)?;
    if body.is_some() {
        // Valid empty object body; any unknown field would already be rejected.
    }
    let (uuid, _) = require_session(&state, &session_id).await?;
    let result = state
        .app
        .session()
        .interrupt_session(uuid.to_string())
        .await
        .map_err(map_app_error)?;
    Ok(Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "session_id": result.session_id,
        "lifecycle_state": result.lifecycle_state,
        "workspace_id": result.workspace_id,
        "runtime_event_count": result.runtime_event_count,
        "last_event_type": result.last_event_type,
    })))
}

pub(crate) async fn set_plan_mode(
    State(state): State<WorkbenchState>,
    path: Result<Path<String>, PathRejection>,
    WorkbenchJson(body): WorkbenchJson<PlanModeBody>,
) -> Result<Json<Value>, WorkbenchApiError> {
    let Path(session_id) = path_or_invalid(path)?;
    let (uuid, _) = require_session(&state, &session_id).await?;
    state
        .app
        .set_session_plan_mode(&SessionId(uuid), body.enabled)
        .await
        .map_err(map_app_error)?;
    Ok(Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "session_id": uuid.to_string(),
        "plan_mode": body.enabled,
    })))
}

#[cfg(test)]
mod tests {
    use axum::http::Method;
    use serde_json::json;

    use super::super::test_support::{call, fixture, router_for_chat_model, BlockingModel};

    async fn create_session(router: &axum::Router) -> String {
        let (status, _, body) = call(
            router,
            Method::POST,
            "/api/workbench/v1/sessions",
            Some(&json!({"title": "workbench"})),
        )
        .await;
        assert_eq!(status, 201, "{body}");
        body["session_id"].as_str().expect("session_id").to_owned()
    }

    #[tokio::test]
    async fn capabilities_reports_personal_workbench_v1_flags() {
        let (router, _app, _state) = fixture().await;
        let (status, _, body) =
            call(&router, Method::GET, "/api/workbench/v1/capabilities", None).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["schema_version"], "zen.workbench/v1");
        assert_eq!(body["edition"], "personal");
        assert!(body["workspace_id"]
            .as_str()
            .is_some_and(|id| !id.is_empty()));
        assert_eq!(body["listen_address"], "127.0.0.1:54321");
        for feature in [
            "fixed_program",
            "execpolicy",
            "output_artifacts",
            "skill_stages",
            "plan_mode",
            "sse_events",
            "workspace_files",
            "memories",
        ] {
            assert_eq!(body["features"][feature], true, "feature {feature}");
        }
        assert_eq!(body["max_sse_connections"], 8);
    }

    #[tokio::test]
    async fn session_crud_plan_mode_and_transcript_roundtrip() {
        let (router, _app, _state) = fixture().await;
        let session_id = create_session(&router).await;

        let (status, _, list) = call(
            &router,
            Method::GET,
            "/api/workbench/v1/sessions?limit=50",
            None,
        )
        .await;
        assert_eq!(status, 200, "{list}");
        assert_eq!(list["schema_version"], "zen.workbench/v1");
        let items = list["items"].as_array().expect("items");
        let item = items
            .iter()
            .find(|item| item["session_id"] == session_id.as_str())
            .expect("created session in list");
        assert_eq!(item["title"], "workbench");
        assert_eq!(item["plan_mode"], false);
        assert!(item["runtime_event_count"]
            .as_u64()
            .is_some_and(|count| count >= 1));

        let (status, _, detail) = call(
            &router,
            Method::GET,
            &format!("/api/workbench/v1/sessions/{session_id}"),
            None,
        )
        .await;
        assert_eq!(status, 200, "{detail}");
        assert_eq!(detail["session_id"], session_id.as_str());
        assert_eq!(detail["plan_mode"], false);
        assert!(detail["active_stage"].is_null());

        let (status, _, updated) = call(
            &router,
            Method::PUT,
            &format!("/api/workbench/v1/sessions/{session_id}/plan-mode"),
            Some(&json!({"enabled": true})),
        )
        .await;
        assert_eq!(status, 200, "{updated}");
        assert_eq!(updated["plan_mode"], true);
        let (_, _, detail) = call(
            &router,
            Method::GET,
            &format!("/api/workbench/v1/sessions/{session_id}"),
            None,
        )
        .await;
        assert_eq!(detail["plan_mode"], true);

        let (status, _, transcript) = call(
            &router,
            Method::GET,
            &format!("/api/workbench/v1/sessions/{session_id}/transcript?limit=200"),
            None,
        )
        .await;
        assert_eq!(status, 200, "{transcript}");
        assert_eq!(transcript["session_id"], session_id.as_str());
        assert!(transcript["items"].is_array());
        assert!(transcript["runtime_event_count"]
            .as_u64()
            .is_some_and(|count| count >= 1));
    }

    #[tokio::test]
    async fn submit_turn_returns_202_and_completes_in_server_owned_task() {
        let (router, _app, _state) = fixture().await;
        let session_id = create_session(&router).await;
        let (status, _, accepted) = call(
            &router,
            Method::POST,
            &format!("/api/workbench/v1/sessions/{session_id}/turns"),
            Some(&json!({"prompt": "hello workbench"})),
        )
        .await;
        assert_eq!(status, 202, "{accepted}");
        assert_eq!(accepted["schema_version"], "zen.workbench/v1");
        assert_eq!(accepted["session_id"], session_id.as_str());
        assert_eq!(accepted["status"], "accepted");
        assert!(uuid::Uuid::parse_str(accepted["turn_id"].as_str().unwrap()).is_ok());
        assert_eq!(
            accepted["events_url"],
            format!("/api/workbench/v1/sessions/{session_id}/events")
        );

        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
        let transcript = loop {
            let (status, _, body) = call(
                &router,
                Method::GET,
                &format!("/api/workbench/v1/sessions/{session_id}/transcript?limit=200"),
                None,
            )
            .await;
            assert_eq!(status, 200, "{body}");
            let has_assistant = body["items"].as_array().is_some_and(|items| {
                items.iter().any(|item| {
                    item["role"] == "assistant"
                        && item["text"].as_str().is_some_and(|text| !text.is_empty())
                })
            });
            if has_assistant {
                break body;
            }
            if tokio::time::Instant::now() >= deadline {
                panic!("assistant response did not arrive: {body}");
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        };
        assert!(transcript["runtime_event_count"].as_u64().unwrap() >= 3);
    }

    #[tokio::test]
    async fn cancel_turn_and_interrupt_session_return_structured_status() {
        let (router, _app, _state) = fixture().await;
        let session_id = create_session(&router).await;
        let turn_id = uuid::Uuid::new_v4().to_string();
        let (status, _, cancelled) = call(
            &router,
            Method::POST,
            &format!("/api/workbench/v1/sessions/{session_id}/turns/{turn_id}/cancel"),
            Some(&json!({"reason": "operator"})),
        )
        .await;
        assert_eq!(status, 200, "{cancelled}");
        assert_eq!(cancelled["schema_version"], "zen.workbench/v1");
        assert_eq!(cancelled["session_id"], session_id.as_str());
        assert_eq!(cancelled["turn_id"], turn_id.as_str());
        assert!(cancelled["outcome"].is_string());
        assert!(cancelled["last_event_sequence"].as_u64().is_some());

        let (status, _, interrupted) = call(
            &router,
            Method::POST,
            &format!("/api/workbench/v1/sessions/{session_id}/interrupt"),
            Some(&json!({})),
        )
        .await;
        assert_eq!(status, 200, "{interrupted}");
        assert_eq!(interrupted["session_id"], session_id.as_str());
        assert_eq!(interrupted["lifecycle_state"], "INTERRUPTED");

        let (status, _, detail) = call(
            &router,
            Method::GET,
            &format!("/api/workbench/v1/sessions/{session_id}"),
            None,
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(detail["lifecycle_state"], "INTERRUPTED");

        let (status, _, rejected) = call(
            &router,
            Method::POST,
            &format!("/api/workbench/v1/sessions/{session_id}/turns"),
            Some(&json!({"prompt": "hello"})),
        )
        .await;
        assert_eq!(status, 409, "{rejected}");
        assert_eq!(rejected["error"], "workbench.conflict");

        let (status, _, missing) = call(
            &router,
            Method::POST,
            "/api/workbench/v1/sessions/00000000-0000-4000-8000-000000000000/interrupt",
            Some(&json!({})),
        )
        .await;
        assert_eq!(status, 404, "{missing}");
        assert_eq!(missing["error"], "workbench.not_found");
    }

    #[tokio::test]
    async fn submit_turn_validates_skill_names_and_cross_session_cancel_is_not_found() {
        let (router, _app, _state) = fixture().await;
        let session_id = create_session(&router).await;
        for skill_names in [
            json!(["bad skill"]),
            json!(["../escape"]),
            json!(["dup", "dup"]),
        ] {
            let (status, _, body) = call(
                &router,
                Method::POST,
                &format!("/api/workbench/v1/sessions/{session_id}/turns"),
                Some(&json!({"prompt": "hello", "skill_names": skill_names})),
            )
            .await;
            assert_eq!(status, 400, "{body}");
            assert_eq!(body["error"], "workbench.invalid_input");
        }

        let (status, _, accepted) = call(
            &router,
            Method::POST,
            &format!("/api/workbench/v1/sessions/{session_id}/turns"),
            Some(&json!({"prompt": "hello mismatch"})),
        )
        .await;
        assert_eq!(status, 202, "{accepted}");
        let turn_id = accepted["turn_id"].as_str().unwrap().to_owned();
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            let (_, _, detail) = call(
                &router,
                Method::GET,
                &format!("/api/workbench/v1/sessions/{session_id}"),
                None,
            )
            .await;
            if detail["latest_task_lifecycle_state"] == "COMPLETED" {
                break;
            }
            assert!(tokio::time::Instant::now() < deadline);
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        let other_session = create_session(&router).await;
        let (status, _, mismatch) = call(
            &router,
            Method::POST,
            &format!("/api/workbench/v1/sessions/{other_session}/turns/{turn_id}/cancel"),
            Some(&json!({})),
        )
        .await;
        assert_eq!(status, 404, "{mismatch}");
        assert_eq!(mismatch["error"], "workbench.not_found");
    }

    #[tokio::test]
    async fn malformed_query_and_method_mismatch_use_workbench_error_envelope() {
        let (router, _app, _state) = fixture().await;
        let (status, _, body) = call(
            &router,
            Method::GET,
            "/api/workbench/v1/sessions?limit=%ZZ",
            None,
        )
        .await;
        assert_eq!(status, 400, "{body}");
        assert_eq!(body["schema_version"], "zen.workbench.error/v1");
        assert_eq!(body["error"], "workbench.invalid_input");

        let (status, _, body) = call(
            &router,
            Method::POST,
            "/api/workbench/v1/capabilities",
            Some(&json!({})),
        )
        .await;
        assert_eq!(status, 405, "{body}");
        assert_eq!(body["schema_version"], "zen.workbench.error/v1");
        assert_eq!(body["error"], "workbench.method_not_allowed");
    }

    #[tokio::test]
    async fn unknown_fields_in_turn_or_session_body_rejected_with_400() {
        let (router, _app, _state) = fixture().await;
        let (status, _, body) = call(
            &router,
            Method::POST,
            "/api/workbench/v1/sessions",
            Some(&json!({"title": "x", "unexpected": true})),
        )
        .await;
        assert_eq!(status, 400, "{body}");
        assert_eq!(body["error"], "workbench.invalid_input");

        let session_id = create_session(&router).await;
        let (status, _, body) = call(
            &router,
            Method::POST,
            &format!("/api/workbench/v1/sessions/{session_id}/turns"),
            Some(&json!({"prompt": "hello", "bogus": 1})),
        )
        .await;
        assert_eq!(status, 400, "{body}");
        assert_eq!(body["error"], "workbench.invalid_input");

        let (status, _, body) = call(
            &router,
            Method::POST,
            &format!("/api/workbench/v1/sessions/{session_id}/turns"),
            Some(&json!({"prompt": "hello", "subagent_preset": "unknown"})),
        )
        .await;
        assert_eq!(status, 400, "{body}");
        assert_eq!(body["error"], "workbench.invalid_input");

        let (status, _, body) = call(
            &router,
            Method::POST,
            &format!("/api/workbench/v1/sessions/{session_id}/turns"),
            Some(&json!({"prompt": "hello", "interaction_capabilities": ["bogus"]})),
        )
        .await;
        assert_eq!(status, 400, "{body}");
        assert_eq!(body["error"], "workbench.invalid_input");
    }

    #[tokio::test]
    async fn immediate_cancel_after_202_is_accepted_and_prevents_turn_completion() {
        let model = BlockingModel::default();
        let (router, app, _state) = router_for_chat_model(model.clone()).await;
        let session_id = create_session(&router).await;
        let (status, _, accepted) = call(
            &router,
            Method::POST,
            &format!("/api/workbench/v1/sessions/{session_id}/turns"),
            Some(&json!({"prompt": "block until cancelled"})),
        )
        .await;
        assert_eq!(status, 202, "{accepted}");
        let turn_id = accepted["turn_id"].as_str().expect("turn_id").to_owned();
        let (status, _, cancelled) = call(
            &router,
            Method::POST,
            &format!("/api/workbench/v1/sessions/{session_id}/turns/{turn_id}/cancel"),
            Some(&json!({"reason": "immediate cancel"})),
        )
        .await;
        assert_eq!(status, 200, "{cancelled}");
        assert_eq!(cancelled["outcome"], "accepted", "{cancelled}");

        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let events = app
                .session()
                .list_runtime_events_after(session_id.clone(), 0)
                .await
                .expect("runtime events");
            if events
                .iter()
                .any(|event| event.event_kind == "TurnCancelled")
            {
                assert!(
                    !events
                        .iter()
                        .any(|event| event.event_kind == "AssistantTurnCompleted"),
                    "cancelled turn must not complete"
                );
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "immediate cancel did not persist TurnCancelled"
            );
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        let detail = call(
            &router,
            Method::GET,
            &format!("/api/workbench/v1/sessions/{session_id}"),
            None,
        )
        .await;
        assert_eq!(detail.0, 200);
    }

    #[tokio::test]
    async fn shutdown_and_drain_cancels_active_turn_within_bound() {
        let model = BlockingModel::default();
        let (router, _app, state) = router_for_chat_model(model.clone()).await;
        let session_id = create_session(&router).await;
        let (status, _, accepted) = call(
            &router,
            Method::POST,
            &format!("/api/workbench/v1/sessions/{session_id}/turns"),
            Some(&json!({"prompt": "block during shutdown"})),
        )
        .await;
        assert_eq!(status, 202, "{accepted}");
        tokio::time::timeout(std::time::Duration::from_secs(5), model.entered.notified())
            .await
            .expect("model should start");
        let started = tokio::time::Instant::now();
        tokio::time::timeout(
            std::time::Duration::from_secs(8),
            state.shutdown_and_drain(),
        )
        .await
        .expect("shutdown_and_drain must be bounded");
        assert!(
            started.elapsed() < std::time::Duration::from_secs(8),
            "drain exceeded bound"
        );
    }
}
