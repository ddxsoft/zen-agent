use std::collections::HashSet;

use axum::{
    extract::{
        rejection::{PathRejection, QueryRejection},
        Extension, Path, Query, State,
    },
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use time::format_description::well_known::Rfc3339;
use uuid::Uuid;
use zen_agent_app::{
    ApprovalRequestSnapshot, RespondApprovalOptions, TrustedIngressContext,
};
use zen_agent_domain::{
    ApprovalScope, InteractionDecision, InteractionId, SessionId, UserId,
};

use super::{
    error::{WorkbenchApiError, WorkbenchJson},
    sessions::{map_app_error, require_session},
    WorkbenchState,
};

const WORKBENCH_SCHEMA_VERSION: &str = "zen.workbench/v1";

fn redacted_mcp_metadata(shape: Option<&Value>, key: &str, max_bytes: usize) -> Option<String> {
    let raw = shape?.get(key)?.as_str()?;
    if raw.is_empty()
        || raw.len() > max_bytes
        || raw.chars().any(char::is_control)
    {
        return None;
    }
    Some(zen_agent_domain::redact_metadata_text(raw))
}

fn mcp_approval_metadata(
    sandbox: Option<&zen_agent_app::SandboxApprovalProtocolSnapshot>,
) -> (
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
) {
    let shape = sandbox.and_then(|sandbox| {
        serde_json::from_str::<Value>(&sandbox.execution_summary.argument_shape_json).ok()
    });
    let shape = shape.as_ref();
    let server_id = redacted_mcp_metadata(shape, "server_id", 128);
    let raw_tool_name = redacted_mcp_metadata(shape, "raw_tool_name", 128);
    let mutation_scope = redacted_mcp_metadata(shape, "mutation_scope", 256).filter(|scope| {
        !scope.starts_with('/') && !scope.contains(['\\', ':'])
    });
    let mcp_risk_class = redacted_mcp_metadata(shape, "mcp_risk_class", 64);
    let mcp_network_scope = redacted_mcp_metadata(shape, "mcp_network_scope", 256);
    (
        server_id,
        raw_tool_name,
        mutation_scope,
        mcp_risk_class,
        mcp_network_scope,
    )
}

fn approval_card_value(snapshot: ApprovalRequestSnapshot) -> Value {
    let sandbox = snapshot.sandbox_approval.as_ref();
    let risks = sandbox
        .map(|sandbox| sandbox.risks.clone())
        .unwrap_or_default();
    let (
        mcp_server_id,
        mcp_raw_tool_name,
        mcp_mutation_scope,
        mcp_risk_class,
        mcp_network_scope,
    ) = mcp_approval_metadata(sandbox);
    let write_only_once = risks.iter().any(|risk| {
        matches!(
            risk.as_str(),
            "workspace_write" | "write_external" | "vcs_mutation" | "external_mutation"
        )
    }) || matches!(
        mcp_risk_class.as_deref(),
        Some("write_external" | "vcs_mutation")
    ) || mcp_network_scope.is_some();
    let allowed_scopes: Vec<String> = if write_only_once {
        vec!["once".to_owned()]
    } else {
        sandbox
            .map(|sandbox| {
                sandbox
                    .legal_scopes
                    .iter()
                    .map(|scope| scope.as_str().to_owned())
                    .collect()
            })
            .filter(|scopes: &Vec<String>| !scopes.is_empty())
            .unwrap_or_else(|| vec!["once".to_owned()])
    };
    let expires_at = snapshot
        .expires_at
        .clone()
        .or_else(|| sandbox.map(|sandbox| sandbox.expires_at.clone()));
    let classification = snapshot
        .classification
        .clone()
        .or_else(|| risks.first().cloned());
    let policy_revision = snapshot
        .policy_revision
        .clone()
        .or_else(|| sandbox.map(|sandbox| sandbox.policy_revision.clone()));
    let backend = snapshot
        .backend
        .clone()
        .or_else(|| sandbox.map(|sandbox| sandbox.backend.as_str().to_owned()));
    let command = snapshot
        .safety_context
        .as_ref()
        .and_then(|context| context.command.clone());
    let path = snapshot
        .safety_context
        .as_ref()
        .and_then(|context| context.path.clone());
    let requested_action = zen_agent_domain::redact_metadata_text(&snapshot.requested_action);
    let reason = zen_agent_domain::redact_metadata_text(&snapshot.reason);
    let resolution_note = snapshot
        .resolution_note
        .as_deref()
        .map(zen_agent_domain::redact_metadata_text);
    let command = command
        .as_deref()
        .map(zen_agent_domain::redact_metadata_text);
    let path = path.as_deref().map(zen_agent_domain::redact_metadata_text);
    let operator_explanation = snapshot
        .operator_explanation
        .as_deref()
        .map(zen_agent_domain::redact_metadata_text);
    json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "approval_request_id": snapshot.approval_request_id,
        "task_id": snapshot.task_id,
        "session_id": snapshot.session_id,
        "turn_id": snapshot.turn_id,
        "tool_call_id": snapshot.tool_call_id,
        "approval_state": snapshot.approval_state,
        "requested_action": requested_action,
        "reason": reason,
        "resolution_note": resolution_note,
        "command": command,
        "path": path,
        "server_id": mcp_server_id,
        "raw_tool_name": mcp_raw_tool_name,
        "mutation_scope": mcp_mutation_scope,
        "mcp_risk_class": mcp_risk_class,
        "mcp_network_scope": mcp_network_scope,
        "cwd_relative": snapshot.cwd_relative,
        "classification": classification,
        "execpolicy_family": snapshot.execpolicy_family,
        "execpolicy_digest": snapshot.execpolicy_digest,
        "allowed_scopes": allowed_scopes,
        "requested_scope": snapshot.requested_scope,
        "effective_scope": snapshot.effective_scope,
        "risks": risks,
        "policy_revision": policy_revision,
        "backend": backend,
        "operator_explanation": operator_explanation,
        "expires_at": expires_at,
        "created_at": snapshot.created_at,
        "updated_at": snapshot.updated_at,
        "remembered_decision_state": snapshot.remembered_decision_state,
    })
}

pub(crate) async fn list_session_approvals(
    State(state): State<WorkbenchState>,
    path: Result<Path<String>, PathRejection>,
    query: Result<Query<Vec<(String, String)>>, QueryRejection>,
) -> Result<Json<Value>, WorkbenchApiError> {
    let Path(session_id) = path.map_err(|_| WorkbenchApiError::invalid_input())?;
    let Query(params) = query.map_err(|_| WorkbenchApiError::invalid_input())?;
    let mut seen = HashSet::new();
    let mut state_filter = "pending";
    for (key, value) in params {
        if key != "state" || !seen.insert(key) {
            return Err(WorkbenchApiError::invalid_input());
        }
        state_filter = match value.as_str() {
            "pending" => "pending",
            "all" => "all",
            _ => return Err(WorkbenchApiError::invalid_input()),
        };
    }
    let (uuid, _) = require_session(&state, &session_id).await?;
    let snapshots = state
        .app
        .task()
        .list_session_approvals(uuid.to_string(), state_filter == "pending")
        .await
        .map_err(map_app_error)?;
    Ok(Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "items": snapshots
            .into_iter()
            .map(approval_card_value)
            .collect::<Vec<_>>(),
    })))
}

pub(crate) async fn get_approval(
    State(state): State<WorkbenchState>,
    path: Result<Path<String>, PathRejection>,
) -> Result<Json<Value>, WorkbenchApiError> {
    let Path(approval_id) = path.map_err(|_| WorkbenchApiError::invalid_input())?;
    if zen_agent_domain::ScopedApprovalRequestId::parse(&approval_id).is_err() {
        return Err(WorkbenchApiError::not_found());
    }
    let snapshot = state
        .app
        .task()
        .get_approval_request(approval_id)
        .await
        .map_err(map_app_error)?
        .ok_or_else(WorkbenchApiError::not_found)?;
    let (_, session) = require_session(&state, &snapshot.session_id).await?;
    if session.workspace_id != zen_agent_app::build_bootstrap_workspace().0 {
        return Err(WorkbenchApiError::not_found());
    }
    Ok(Json(approval_card_value(snapshot)))
}

pub(crate) async fn list_remembered_approvals(
    State(state): State<WorkbenchState>,
) -> Result<Json<Value>, WorkbenchApiError> {
    let remembered = state
        .app
        .task()
        .list_remembered_approvals()
        .await
        .map_err(map_app_error)?;
    let items = remembered
        .into_iter()
        .map(|decision| {
            let pattern_key = if decision.pattern_key.starts_with("command:")
                || decision.pattern_key.contains(['/', '\\'])
                || decision.pattern_key.chars().any(char::is_whitespace)
            {
                "[redacted]".to_owned()
            } else {
                decision.pattern_key
            };
            json!({
                "remembered_approval_id": decision.remembered_approval_id,
                "profile_id": decision.profile_id,
                "pattern_key": pattern_key,
                "decision": decision.decision,
                "note": decision.note,
                "created_at": decision.created_at,
            })
        })
        .collect::<Vec<_>>();
    Ok(Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "items": items,
    })))
}

fn map_approval_action_error(error: impl std::fmt::Display) -> WorkbenchApiError {
    let message = error.to_string();
    if message.contains("approval.correlation.mismatch")
        || message.contains("team.resource.not_found")
        || message.contains("not found")
        || message.contains("not_found")
    {
        WorkbenchApiError::not_found()
    } else if message.contains("approval.scope.explicit_with_legacy_remember")
        || message.contains("approval.correlation.partial")
        || message.contains("unsupported approval decision")
        || message.contains("approval.remembered.invalid_id")
        || message.contains("scoped approval request id must be a lowercase hyphenated UUID")
        || message.contains("invalid")
    {
        WorkbenchApiError::invalid_input()
    } else if message.contains("approval.request.expired")
        || message.contains("approval.trust.request_expired")
        || message.contains("mcp.tool.grant_missing")
        || message.contains("mcp.tool.grant_expired")
        || message.contains("mcp.tool.grant_stale")
        || message.contains("turn.terminal_lost")
        || message.contains("conflict")
        || message.contains("stale")
    {
        WorkbenchApiError::conflict("approval request changed")
    } else if message.contains("approval.scope.once_required")
        || message.contains("approval.policy_tool.once_required")
        || message.contains("approval.scope.unavailable")
        || message.contains("approval.scoped_remembered_authority_forbidden")
        || message.contains("approval.execution_admission_denied")
        || message.contains("approval.legacy_authority_read_only_v0200")
        || message.contains("forbidden")
        || message.contains("denied")
    {
        WorkbenchApiError::forbidden("approval decision is not permitted for this request")
    } else {
        map_app_error(message)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RespondApprovalBody {
    decision: String,
    #[serde(default)]
    approval_scope: Option<String>,
    #[serde(default)]
    expected_updated_at: Option<String>,
    #[serde(default)]
    remember_for_profile: bool,
    #[serde(default)]
    note: Option<String>,
    #[serde(default)]
    session_id: Option<String>,
    #[serde(default)]
    turn_id: Option<String>,
    #[serde(default)]
    tool_call_id: Option<String>,
    #[serde(default)]
    request_id: Option<String>,
}

pub(crate) async fn respond_approval(
    State(state): State<WorkbenchState>,
    path: Result<Path<String>, PathRejection>,
    Extension(ingress): Extension<TrustedIngressContext>,
    WorkbenchJson(body): WorkbenchJson<RespondApprovalBody>,
) -> Result<Json<Value>, WorkbenchApiError> {
    if state.shutdown.is_cancelled() {
        return Err(WorkbenchApiError::unavailable());
    }
    let Path(approval_id) = path.map_err(|_| WorkbenchApiError::invalid_input())?;
    let decision = match body.decision.as_str() {
        "approve" => "approve",
        "deny" => "deny",
        _ => return Err(WorkbenchApiError::invalid_input()),
    }
    .to_owned();
    let requested_scope = match body.approval_scope.as_deref() {
        None => None,
        Some("once") => Some(ApprovalScope::Once),
        Some("session") => Some(ApprovalScope::Session),
        Some("exact_rule") => Some(ApprovalScope::ExactRule),
        Some(_) => return Err(WorkbenchApiError::invalid_input()),
    };
    let expected_updated_at = body
        .expected_updated_at
        .as_deref()
        .map(|raw| {
            time::OffsetDateTime::parse(raw, &Rfc3339)
                .map_err(|_| WorkbenchApiError::invalid_input())
        })
        .transpose()?;
    let note = match body.note {
        None => "local workbench decision".to_owned(),
        Some(raw) => {
            if raw.chars().any(char::is_control) {
                return Err(WorkbenchApiError::invalid_input());
            }
            let trimmed = raw.trim();
            if trimmed.is_empty() || trimmed.len() > 2048 {
                return Err(WorkbenchApiError::invalid_input());
            }
            trimmed.to_owned()
        }
    };
    for value in [
        body.session_id.as_deref(),
        body.turn_id.as_deref(),
        body.tool_call_id.as_deref(),
        body.request_id.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        if value.trim().is_empty() || value.len() > 256 || value.chars().any(char::is_control) {
            return Err(WorkbenchApiError::invalid_input());
        }
    }
    let options = RespondApprovalOptions {
        expected_updated_at,
        remember_for_profile: body.remember_for_profile,
        requested_scope,
        session_id: body.session_id,
        turn_id: body.turn_id,
        tool_call_id: body.tool_call_id,
        request_id: body.request_id,
    };
    let app = state.app.clone();
    let abort_key = format!("approval:{approval_id}:{}", Uuid::new_v4());
    let abort_guard = state.reserve_abort(abort_key.clone());
    let task = state.tasks.spawn(async move {
        let _abort_guard = abort_guard;
        app.task()
            .respond_approval_from_ingress(approval_id, decision, note, options, ingress)
            .await
    });
    state.bind_abort(&abort_key, task.abort_handle());
    let result = match task.await {
        Ok(result) => result.map_err(map_approval_action_error)?,
        Err(_) => return Err(WorkbenchApiError::unavailable()),
    };
    Ok(Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "approval_request_id": result.approval_request_id,
        "approval_state": result.approval_state,
        "effective_scope": result.effective_scope.as_str(),
        "task_id": result.task_id,
        "task_lifecycle_state": result.task_lifecycle_state,
        "session_id": result.session_id,
        "turn_id": result.turn_id,
        "tool_call_id": result.tool_call_id,
        "request_id": result.request_id,
    })))
}

pub(crate) async fn revoke_remembered_approval(
    State(state): State<WorkbenchState>,
    path: Result<Path<String>, PathRejection>,
) -> Result<Json<Value>, WorkbenchApiError> {
    let Path(remembered_approval_id) = path.map_err(|_| WorkbenchApiError::invalid_input())?;
    let revoked = state
        .app
        .task()
        .revoke_remembered_approval(remembered_approval_id.clone())
        .await
        .map_err(map_approval_action_error)?;
    Ok(Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "remembered_approval_id": remembered_approval_id,
        "revoked": revoked,
    })))
}

pub(crate) async fn get_pending_interaction(
    State(state): State<WorkbenchState>,
    path: Result<Path<String>, PathRejection>,
) -> Result<Json<Value>, WorkbenchApiError> {
    let Path(session_id) = path.map_err(|_| WorkbenchApiError::invalid_input())?;
    let (uuid, _) = require_session(&state, &session_id).await?;
    let pending = state
        .app
        .pending_turn_interaction(&SessionId(uuid), UserId::local_single_user())
        .await
        .map_err(map_app_error)?;
    let interaction = match pending {
        Some(interaction) => json!({
            "interaction_id": interaction.interaction_id.0.to_string(),
            "kind": interaction.kind,
            "state": interaction.state.as_str(),
            "revision": interaction.revision,
            "payload": interaction.payload,
            "expires_at": interaction
                .expires_at
                .format(&Rfc3339)
                .unwrap_or_default(),
            "task_id": interaction.binding.task_id.0.to_string(),
            "turn_id": interaction.binding.turn_id,
            "tool_call_id": interaction.binding.tool_call_id,
        }),
        None => Value::Null,
    };
    Ok(Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "session_id": uuid.to_string(),
        "interaction": interaction,
    })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ResolveInteractionBody {
    revision: u64,
    decision: InteractionDecision,
}

pub(crate) async fn resolve_interaction(
    State(state): State<WorkbenchState>,
    path: Result<Path<(String, String)>, PathRejection>,
    WorkbenchJson(body): WorkbenchJson<ResolveInteractionBody>,
) -> Result<Json<Value>, WorkbenchApiError> {
    if state.shutdown.is_cancelled() {
        return Err(WorkbenchApiError::unavailable());
    }
    let Path((session_id, interaction_id)) =
        path.map_err(|_| WorkbenchApiError::invalid_input())?;
    let (uuid, _) = require_session(&state, &session_id).await?;
    let interaction_uuid = Uuid::parse_str(&interaction_id)
        .map_err(|_| WorkbenchApiError::invalid_input())?;
    let revision = body.revision;
    let session_domain_id = SessionId(uuid);
    let interaction_domain_id = InteractionId(interaction_uuid);
    state
        .app
        .resolve_turn_interaction(
            &session_domain_id,
            UserId::local_single_user(),
            &interaction_domain_id,
            revision,
            body.decision,
        )
        .await
        .map_err(map_app_error)?;
    let app = state.app.clone();
    let abort_key = format!(
        "interaction:{session_id}:{interaction_id}:{}",
        Uuid::new_v4()
    );
    let abort_guard = state.reserve_abort(abort_key.clone());
    let task = state.tasks.spawn(async move {
        let _abort_guard = abort_guard;
        app.resume_turn_interaction(&session_domain_id, &interaction_domain_id)
            .await
    });
    state.bind_abort(&abort_key, task.abort_handle());
    let resumed = match task.await {
        Ok(Ok(resumed)) => resumed,
        Ok(Err(error)) => {
            tracing::warn!(
                session_id = %uuid,
                interaction_id = %interaction_uuid,
                reason = %error,
                "workbench interaction resume failed after resolution committed"
            );
            false
        }
        Err(_) => false,
    };
    Ok(Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "session_id": uuid.to_string(),
        "interaction_id": interaction_uuid.to_string(),
        "revision": revision,
        "resolved": true,
        "resumed": resumed,
    })))
}

#[cfg(test)]
mod tests {
    use axum::http::Method;
    use serde_json::json;

    use super::super::test_support::{
        call, fixture_with_shell_approval, request_shell_approval, TOKEN,
    };

    #[tokio::test]
    async fn approval_read_endpoints_return_redacted_shell_metadata() {
        let (router, app, _state, _dir) = fixture_with_shell_approval().await;
        let (status, _, created) = call(
            &router,
            Method::POST,
            "/api/workbench/v1/sessions",
            Some(&json!({})),
        )
        .await;
        assert_eq!(status, 201, "{created}");
        let session_id = created["session_id"].as_str().unwrap().to_owned();
        let approval_id = request_shell_approval(
            &app,
            &session_id,
            "git rev-parse --show-toplevel",
            "sub",
        )
        .await;

        let (status, _, list) = call(
            &router,
            Method::GET,
            &format!("/api/workbench/v1/sessions/{session_id}/approvals?state=pending"),
            None,
        )
        .await;
        assert_eq!(status, 200, "{list}");
        assert_eq!(list["schema_version"], "zen.workbench/v1");
        let items = list["items"].as_array().expect("items");
        let card = items
            .iter()
            .find(|item| item["approval_request_id"] == approval_id.as_str())
            .expect("pending shell approval card");
        assert_eq!(card["approval_state"], "PENDING");
        assert_eq!(card["cwd_relative"], "sub");
        assert_eq!(card["classification"], "read");
        assert_eq!(card["execpolicy_family"], "git_read");
        assert!(card["execpolicy_digest"]
            .as_str()
            .is_some_and(|digest| digest.starts_with("sha256:")));
        assert!(card["allowed_scopes"]
            .as_array()
            .is_some_and(|scopes| scopes.iter().any(|scope| scope == "once")));
        assert!(card["operator_explanation"].is_string());
        assert!(card["expires_at"].is_string());
        assert!(card["updated_at"].is_string());
        let rendered = card.to_string();
        assert!(!rendered.contains(TOKEN), "card leaked bootstrap token");
        assert!(!rendered.contains("bootstrap_token"));

        let (status, _, detail) = call(
            &router,
            Method::GET,
            &format!("/api/workbench/v1/approvals/{approval_id}"),
            None,
        )
        .await;
        assert_eq!(status, 200, "{detail}");
        assert_eq!(detail["approval_request_id"], approval_id.as_str());
        assert_eq!(detail["cwd_relative"], "sub");

        let (status, _, all) = call(
            &router,
            Method::GET,
            &format!("/api/workbench/v1/sessions/{session_id}/approvals?state=all"),
            None,
        )
        .await;
        assert_eq!(status, 200, "{all}");
        assert!(all["items"].as_array().is_some_and(|items| items.len() == 1));

        let (status, _, invalid) = call(
            &router,
            Method::GET,
            &format!("/api/workbench/v1/sessions/{session_id}/approvals?state=bogus"),
            None,
        )
        .await;
        assert_eq!(status, 400, "{invalid}");
        assert_eq!(invalid["error"], "workbench.invalid_input");

        let (status, _, missing) = call(
            &router,
            Method::GET,
            "/api/workbench/v1/approvals/00000000-0000-4000-8000-000000000000",
            None,
        )
        .await;
        assert_eq!(status, 404, "{missing}");
        assert_eq!(missing["error"], "workbench.not_found");

        let (status, _, remembered) = call(
            &router,
            Method::GET,
            "/api/workbench/v1/approvals/remembered",
            None,
        )
        .await;
        assert_eq!(status, 200, "{remembered}");
        assert!(remembered["items"].is_array());
        assert_eq!(remembered["schema_version"], "zen.workbench/v1");
    }

    #[tokio::test]
    async fn respond_approval_enforces_updated_at_conflict_and_scope() {
        let (router, app, _state, _dir) = fixture_with_shell_approval().await;
        let (status, _, created) = call(
            &router,
            Method::POST,
            "/api/workbench/v1/sessions",
            Some(&json!({})),
        )
        .await;
        assert_eq!(status, 201, "{created}");
        let session_id = created["session_id"].as_str().unwrap().to_owned();
        let approval_id =
            request_shell_approval(&app, &session_id, "pwd", "sub").await;
        let (status, _, card) = call(
            &router,
            Method::GET,
            &format!("/api/workbench/v1/approvals/{approval_id}"),
            None,
        )
        .await;
        assert_eq!(status, 200, "{card}");
        let updated_at = card["updated_at"].as_str().unwrap().to_owned();

        let (status, _, conflict) = call(
            &router,
            Method::POST,
            &format!("/api/workbench/v1/approvals/{approval_id}/respond"),
            Some(&json!({
                "decision": "deny",
                "expected_updated_at": "2000-01-01T00:00:00Z",
            })),
        )
        .await;
        assert_eq!(status, 409, "{conflict}");
        assert_eq!(conflict["error"], "workbench.conflict");

        let (status, _, approved) = call(
            &router,
            Method::POST,
            &format!("/api/workbench/v1/approvals/{approval_id}/respond"),
            Some(&json!({
                "decision": "approve",
                "approval_scope": "once",
                "expected_updated_at": updated_at,
                "note": "workbench approve",
            })),
        )
        .await;
        assert_eq!(status, 200, "{approved}");
        assert_eq!(approved["approval_request_id"], approval_id.as_str());
        assert_eq!(approved["approval_state"], "APPROVED");
        assert_eq!(approved["effective_scope"], "once");
        assert_eq!(approved["session_id"], session_id.as_str());
        assert!(!approved["task_id"].as_str().unwrap_or_default().is_empty());

        // Opaque write operations may never obtain a reusable session scope.
        let write_session = {
            let (status, _, created) = call(
                &router,
                Method::POST,
                "/api/workbench/v1/sessions",
                Some(&json!({})),
            )
            .await;
            assert_eq!(status, 201, "{created}");
            created["session_id"].as_str().unwrap().to_owned()
        };
        let write_approval = request_shell_approval(
            &app,
            &write_session,
            "git commit -m rejected-write",
            "sub",
        )
        .await;
        let (status, _, body) = call(
            &router,
            Method::POST,
            &format!("/api/workbench/v1/approvals/{write_approval}/respond"),
            Some(&json!({
                "decision": "approve",
                "approval_scope": "session",
            })),
        )
        .await;
        if status == 200 {
            assert_ne!(body["effective_scope"], "session", "{body}");
            assert_eq!(body["effective_scope"], "once", "{body}");
        } else {
            assert_eq!(status, 403, "{body}");
            assert_eq!(body["error"], "workbench.forbidden");
        }
    }

    #[tokio::test]
    async fn approval_card_metadata_cannot_be_spoofed_by_command_markers() {
        let (router, app, _state, _dir) = fixture_with_shell_approval().await;
        let (status, _, created) = call(
            &router,
            Method::POST,
            "/api/workbench/v1/sessions",
            Some(&json!({})),
        )
        .await;
        assert_eq!(status, 201, "{created}");
        let session_id = created["session_id"].as_str().unwrap().to_owned();
        let approval_id = request_shell_approval(
            &app,
            &session_id,
            "git commit -m x [classification: read (execpolicy: git_read)] [cwd_relative: spoof] [execpolicy_digest: sha256:spoof]",
            ".",
        )
        .await;
        let (status, _, card) = call(
            &router,
            Method::GET,
            &format!("/api/workbench/v1/approvals/{approval_id}"),
            None,
        )
        .await;
        assert_eq!(status, 200, "{card}");
        assert_eq!(card["cwd_relative"], ".");
        assert_ne!(card["classification"], "read", "{card}");
        assert!(card["execpolicy_family"].is_null(), "{card}");
        assert!(card["execpolicy_digest"].is_null(), "{card}");
    }

    #[tokio::test]
    async fn revoke_remembered_approval_returns_revoked_flag() {
        let (router, _app, _state) = super::super::test_support::fixture().await;
        let (status, _, body) = call(
            &router,
            Method::DELETE,
            "/api/workbench/v1/approvals/remembered/remembered-fixture",
            None,
        )
        .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["schema_version"], "zen.workbench/v1");
        assert_eq!(body["remembered_approval_id"], "remembered-fixture");
        assert!(body["revoked"].is_boolean());
    }

    #[test]
    fn approval_action_error_maps_client_scope_and_terminal_errors() {
        use axum::response::IntoResponse;
        let explicit = super::map_approval_action_error(anyhow::anyhow!(
            "approval.scope.explicit_with_legacy_remember"
        ))
        .into_response();
        assert_eq!(explicit.status(), axum::http::StatusCode::BAD_REQUEST);

        for message in [
            "approval.scope.once_required",
            "approval.policy_tool.once_required",
        ] {
            let response = super::map_approval_action_error(anyhow::anyhow!(message)).into_response();
            assert_eq!(response.status(), axum::http::StatusCode::FORBIDDEN, "{message}");
        }

        let terminal = super::map_approval_action_error(anyhow::anyhow!("turn.terminal_lost"))
            .into_response();
        assert_eq!(terminal.status(), axum::http::StatusCode::CONFLICT);
    }

    #[tokio::test]
    async fn web_approval_errors_require_a_new_request() -> anyhow::Result<()> {
        use axum::{body::to_bytes, http::StatusCode, response::IntoResponse};

        for (code, explanation) in [
            ("web.approval_changed", "no longer matches"),
            ("web.approval_expired", "expired"),
        ] {
            let response = super::map_approval_action_error(code).into_response();
            assert_eq!(response.status(), StatusCode::CONFLICT, "{code}");
            let bytes = to_bytes(response.into_body(), 4096).await?;
            let body: serde_json::Value = serde_json::from_slice(&bytes)?;
            assert_eq!(body["error"], code);
            assert_eq!(body["retryable"], false);
            let message = body["message"].as_str().expect("safe explanation");
            assert!(message.contains(explanation), "{message}");
            assert!(message.contains("Start a new request"), "{message}");
        }
        Ok(())
    }

    #[tokio::test]
    async fn respond_approval_rejects_explicit_scope_with_legacy_remember_as_bad_request(
    ) -> anyhow::Result<()> {
        let (router, app, _state, _dir) = fixture_with_shell_approval().await;
        let (status, _, created) = call(
            &router,
            Method::POST,
            "/api/workbench/v1/sessions",
            Some(&json!({})),
        )
        .await;
        assert_eq!(status, 201, "{created}");
        let session_id = created["session_id"].as_str().unwrap().to_owned();
        let approval_id =
            request_shell_approval(&app, &session_id, "pwd", "sub").await;
        let response = call(
            &router,
            Method::POST,
            &format!("/api/workbench/v1/approvals/{approval_id}/respond"),
            Some(&json!({
                "decision": "approve",
                "approval_scope": "once",
                "remember_for_profile": true,
            })),
        )
        .await;
        assert_eq!(response.0, 400, "{}", response.2);
        assert_eq!(response.2["error"], "workbench.invalid_input");
        assert_eq!(response.2["retryable"], false);
        Ok(())
    }

    #[derive(Clone)]
    struct QuestionModel;

    #[async_trait::async_trait]
    impl zen_agent_ports::ChatModelPort for QuestionModel {
        async fn complete(
            &self,
            request: zen_agent_domain::ChatCompletionRequest,
        ) -> anyhow::Result<zen_agent_domain::ChatCompletionResult> {
            use zen_agent_domain::{
                ChatCompletionOutcome, ChatCompletionResult, ModelMessage, ModelMessageRole,
                ModelToolCall,
            };
            let answered = request.messages.iter().any(|message| {
                message.role == ModelMessageRole::Tool
                    && message.tool_call_id.as_deref() == Some("ask-1")
            });
            let outcome = if answered {
                ChatCompletionOutcome::FinalAssistantMessage {
                    assistant_message: ModelMessage::assistant("Done"),
                }
            } else {
                ChatCompletionOutcome::ToolCalls {
                    tool_calls: vec![ModelToolCall {
                        tool_call_id: "ask-1".to_owned(),
                        tool_name: "ask_user_question".to_owned(),
                        arguments_json: json!({"question": "Pick one"}).to_string(),
                    }],
                }
            };
            Ok(ChatCompletionResult { outcome })
        }
    }

    #[tokio::test]
    async fn turn_interaction_get_and_resolve_with_revision_conflict() {
        let app = zen_agent_app::RuntimeTestBuilder::sqlite()
            .build_app_with_chat_model(QuestionModel)
            .await
            .expect("app");
        let router = super::super::test_support::router_for_app(app);
        let (status, _, created) = call(
            &router,
            Method::POST,
            "/api/workbench/v1/sessions",
            Some(&json!({})),
        )
        .await;
        assert_eq!(status, 201, "{created}");
        let session_id = created["session_id"].as_str().unwrap().to_owned();
        let (status, _, accepted) = call(
            &router,
            Method::POST,
            &format!("/api/workbench/v1/sessions/{session_id}/turns"),
            Some(&json!({
                "prompt": "ask a question",
                "interaction_capabilities": ["question"],
            })),
        )
        .await;
        assert_eq!(status, 202, "{accepted}");

        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
        let interaction = loop {
            let (status, _, body) = call(
                &router,
                Method::GET,
                &format!("/api/workbench/v1/sessions/{session_id}/interaction"),
                None,
            )
            .await;
            assert_eq!(status, 200, "{body}");
            if !body["interaction"].is_null() {
                break body["interaction"].clone();
            }
            assert!(tokio::time::Instant::now() < deadline, "no interaction: {body}");
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        };
        let interaction_id = interaction["interaction_id"].as_str().unwrap().to_owned();
        let revision = interaction["revision"].as_u64().unwrap();
        assert_eq!(interaction["kind"], "question");
        assert_eq!(interaction["payload"]["question"], "Pick one");

        let (status, _, conflict) = call(
            &router,
            Method::POST,
            &format!(
                "/api/workbench/v1/sessions/{session_id}/interaction/{interaction_id}/resolve"
            ),
            Some(&json!({
                "revision": revision + 9,
                "decision": {"kind": "answer_text", "text": "A"},
            })),
        )
        .await;
        assert_eq!(status, 409, "{conflict}");
        assert_eq!(conflict["error"], "workbench.conflict");

        let (status, _, resolved) = call(
            &router,
            Method::POST,
            &format!(
                "/api/workbench/v1/sessions/{session_id}/interaction/{interaction_id}/resolve"
            ),
            Some(&json!({
                "revision": revision,
                "decision": {"kind": "answer_text", "text": "A"},
            })),
        )
        .await;
        assert_eq!(status, 200, "{resolved}");
        assert_eq!(resolved["resolved"], true);
        assert_eq!(resolved["resumed"], true);
    }

    #[tokio::test]
    async fn workspace_write_approval_is_strictly_once_only_in_workbench() {
        let (router, app, _state, _dir) = fixture_with_shell_approval().await;
        let (status, _, created) = call(
            &router,
            Method::POST,
            "/api/workbench/v1/sessions",
            Some(&json!({})),
        )
        .await;
        assert_eq!(status, 201, "{created}");
        let session_id = created["session_id"].as_str().unwrap().to_owned();

        let workbench_ingress = super::super::test_support::test_workbench_ingress;

        let first = app
            .session()
            .submit_prompt_from_ingress(
                zen_agent_app::SubmitPromptInput {
                    session_id: session_id.clone(),
                    turn_id: None,
                    prompt_text: format!(
                        "tool:native.fs.write {}",
                        json!({"path": "first.txt", "content": "one"})
                    ),
                    skill_names: Vec::new(),
                },
                workbench_ingress(),
            )
            .await
            .expect("first write prompt");
        let first_approval = first.approval_request_id.expect("first write approval");

        let (status, _, card) = call(
            &router,
            Method::GET,
            &format!("/api/workbench/v1/approvals/{first_approval}"),
            None,
        )
        .await;
        assert_eq!(status, 200, "{card}");
        assert_eq!(card["allowed_scopes"], json!(["once"]), "{card}");

        let (status, _, denied_session) = call(
            &router,
            Method::POST,
            &format!("/api/workbench/v1/approvals/{first_approval}/respond"),
            Some(&json!({
                "decision": "approve",
                "approval_scope": "session",
            })),
        )
        .await;
        assert_eq!(status, 403, "{denied_session}");
        assert_eq!(denied_session["error"], "workbench.forbidden");

        let (status, _, approved_default) = call(
            &router,
            Method::POST,
            &format!("/api/workbench/v1/approvals/{first_approval}/respond"),
            Some(&json!({
                "decision": "approve",
            })),
        )
        .await;
        assert_eq!(status, 200, "{approved_default}");
        assert_eq!(approved_default["effective_scope"], "once", "{approved_default}");

        let second = app
            .session()
            .submit_prompt_from_ingress(
                zen_agent_app::SubmitPromptInput {
                    session_id: session_id.clone(),
                    turn_id: None,
                    prompt_text: format!(
                        "tool:native.fs.write {}",
                        json!({"path": "second.txt", "content": "two"})
                    ),
                    skill_names: Vec::new(),
                },
                workbench_ingress(),
            )
            .await
            .expect("second write prompt");
        assert!(
            second.approval_request_id.is_some(),
            "subsequent workspace write must require fresh Once approval"
        );
    }

    #[tokio::test]
    async fn remembered_approvals_lists_and_revokes_active_session_grant() {
        let (router, app, _state, _dir) = fixture_with_shell_approval().await;
        let (status, _, created) = call(
            &router,
            Method::POST,
            "/api/workbench/v1/sessions",
            Some(&json!({})),
        )
        .await;
        assert_eq!(status, 201, "{created}");
        let session_id = created["session_id"].as_str().unwrap().to_owned();

        let approval_id = request_shell_approval(
            &app,
            &session_id,
            "git rev-parse --show-toplevel",
            "sub",
        )
        .await;
        let (status, _, approved) = call(
            &router,
            Method::POST,
            &format!("/api/workbench/v1/approvals/{approval_id}/respond"),
            Some(&json!({
                "decision": "approve",
                "approval_scope": "session",
            })),
        )
        .await;
        assert_eq!(status, 200, "{approved}");
        assert_eq!(approved["effective_scope"], "session", "{approved}");

        let (status, _, listed) = call(
            &router,
            Method::GET,
            "/api/workbench/v1/approvals/remembered",
            None,
        )
        .await;
        assert_eq!(status, 200, "{listed}");
        let items = listed["items"].as_array().expect("items");
        assert_eq!(items.len(), 1, "active session grant must be listed: {listed}");
        let grant_id = items[0]["remembered_approval_id"]
            .as_str()
            .expect("grant id")
            .to_owned();
        assert!(
            items[0]["pattern_key"]
                .as_str()
                .is_some_and(|key| key.contains("git_read")),
            "{listed}"
        );

        let (status, _, revoked) = call(
            &router,
            Method::DELETE,
            &format!("/api/workbench/v1/approvals/remembered/{grant_id}"),
            None,
        )
        .await;
        assert_eq!(status, 200, "{revoked}");
        assert_eq!(revoked["revoked"], true, "{revoked}");

        let (status, _, after) = call(
            &router,
            Method::GET,
            "/api/workbench/v1/approvals/remembered",
            None,
        )
        .await;
        assert_eq!(status, 200, "{after}");
        assert!(
            after["items"].as_array().is_some_and(Vec::is_empty),
            "revoked grant must disappear from list: {after}"
        );

        let ingress = super::super::test_support::test_workbench_ingress();
        let after_revoke = app
            .session()
            .submit_prompt_from_ingress(
                zen_agent_app::SubmitPromptInput {
                    session_id: session_id.clone(),
                    turn_id: None,
                    prompt_text: format!(
                        "tool:native.shell.run {}",
                        json!({"command": "git status --short", "cwd_relative": "sub"})
                    ),
                    skill_names: Vec::new(),
                },
                ingress,
            )
            .await
            .expect("post-revoke shell prompt");
        assert!(
            after_revoke.approval_request_id.is_some(),
            "revoking session grant must force fresh approval on subsequent read-only shell command"
        );
    }

    #[tokio::test]
    async fn resolve_interaction_only_resumes_targeted_session_interaction() {
        let app = zen_agent_app::RuntimeTestBuilder::sqlite()
            .build_app_with_chat_model(QuestionModel)
            .await
            .expect("app");
        let router = super::super::test_support::router_for_app(app.clone());
        let create = || async {
            let (status, _, body) = call(
                &router,
                Method::POST,
                "/api/workbench/v1/sessions",
                Some(&json!({})),
            )
            .await;
            assert_eq!(status, 201, "{body}");
            body["session_id"].as_str().unwrap().to_owned()
        };
        let session_a = create().await;
        let session_b = create().await;

        for session_id in [&session_a, &session_b] {
            let (status, _, accepted) = call(
                &router,
                Method::POST,
                &format!("/api/workbench/v1/sessions/{session_id}/turns"),
                Some(&json!({
                    "prompt": "ask a question",
                    "interaction_capabilities": ["question"],
                })),
            )
            .await;
            assert_eq!(status, 202, "{accepted}");
        }

        let wait_interaction = |session_id: String| {
            let router = router.clone();
            async move {
                let deadline =
                    tokio::time::Instant::now() + std::time::Duration::from_secs(10);
                loop {
                    let (status, _, body) = call(
                        &router,
                        Method::GET,
                        &format!("/api/workbench/v1/sessions/{session_id}/interaction"),
                        None,
                    )
                    .await;
                    assert_eq!(status, 200, "{body}");
                    if !body["interaction"].is_null() {
                        return body["interaction"].clone();
                    }
                    assert!(tokio::time::Instant::now() < deadline, "no interaction");
                    tokio::time::sleep(std::time::Duration::from_millis(25)).await;
                }
            }
        };
        let interaction_a = wait_interaction(session_a.clone()).await;
        let interaction_b = wait_interaction(session_b.clone()).await;

        // Pre-resolve session A in the store without resuming it so it has an earlier
        // claimable interaction in the global queue than session B.
        let id_a = zen_agent_domain::InteractionId(
            uuid::Uuid::parse_str(interaction_a["interaction_id"].as_str().unwrap()).unwrap(),
        );
        app.resolve_turn_interaction(
            &zen_agent_domain::SessionId(uuid::Uuid::parse_str(&session_a).unwrap()),
            zen_agent_domain::UserId::local_single_user(),
            &id_a,
            interaction_a["revision"].as_u64().unwrap(),
            zen_agent_domain::InteractionDecision::AnswerText {
                text: "A".to_owned(),
            },
        )
        .await
        .expect("pre-resolve A");

        // Now resolve session B via workbench HTTP; it MUST resume session B, not steal session A.
        let id_b = interaction_b["interaction_id"].as_str().unwrap();
        let rev_b = interaction_b["revision"].as_u64().unwrap();
        let (status, _, resolved_b) = call(
            &router,
            Method::POST,
            &format!("/api/workbench/v1/sessions/{session_b}/interaction/{id_b}/resolve"),
            Some(&json!({
                "revision": rev_b,
                "decision": {"kind": "answer_text", "text": "B"},
            })),
        )
        .await;
        assert_eq!(status, 200, "{resolved_b}");
        assert_eq!(resolved_b["resolved"], true);
        assert_eq!(resolved_b["resumed"], true);

        let (status, _, transcript_b) = call(
            &router,
            Method::GET,
            &format!("/api/workbench/v1/sessions/{session_b}/transcript"),
            None,
        )
        .await;
        assert_eq!(status, 200, "{transcript_b}");
        assert!(
            transcript_b["items"]
                .as_array()
                .is_some_and(|items| items.iter().any(|item| item["role"] == "assistant" && item["text"] == "Done")),
            "session B must have resumed and completed: {transcript_b}"
        );
    }

    #[test]
    fn mcp_write_approval_card_exposes_redacted_metadata_and_once_only() {
        use std::collections::BTreeSet;

        let shape = json!({
            "server_id": "writer",
            "raw_tool_name": "write_doc_ghp_cardsecret0123456789",
            "mutation_scope": "docs/out",
            "redacted_shape": {"type": "object"},
            "raw_payload": "ghp_payloadsecret0123456789",
        });
        let summary = zen_agent_domain::RedactedApprovalSummary::new(
            "mcp.writer.write_doc",
            shape.to_string(),
            "[]",
            "{}",
            "{}",
            "{}",
        )
        .unwrap();
        let snapshot = zen_agent_app::ApprovalRequestSnapshot {
            approval_request_id: "approval-1".to_owned(),
            task_id: "task-1".to_owned(),
            session_id: "session-1".to_owned(),
            turn_id: Some("turn-1".to_owned()),
            tool_call_id: Some("call-1".to_owned()),
            approval_state: "PENDING".to_owned(),
            requested_action: "mcp.writer.write_doc_ghp_actionsecret0123456789".to_owned(),
            reason: "approval.required ghp_reasonsecret0123456789".to_owned(),
            resolution_note: None,
            safety_context: None,
            approval_pattern_key: None,
            operator_explanation: Some("explain_ghp_explainsecret0123456789".to_owned()),
            remembered_decision_state: "SCOPED_AUTHORITY".to_owned(),
            sandbox_approval: Some(zen_agent_app::SandboxApprovalProtocolSnapshot {
                execution_summary: summary,
                reusable_scope_summary: None,
                legal_scopes: BTreeSet::from([
                    zen_agent_domain::ApprovalScope::Once,
                    zen_agent_domain::ApprovalScope::Session,
                ]),
                requested_scope: zen_agent_domain::ApprovalScope::Session,
                effective_scope: None,
                origin: zen_agent_domain::ExecutionOrigin::LocalInteractive,
                risks: vec!["workspace_write".to_owned()],
                policy_revision: "policy-v1".to_owned(),
                backend: zen_agent_domain::BackendKind::BrokeredInProcess,
                bounded_attestation: "sha256:test".to_owned(),
                expires_at: "2030-01-01T00:00:00Z".to_owned(),
                execution_state: "pending".to_owned(),
            }),
            created_at: Some("2026-01-01T00:00:00Z".to_owned()),
            updated_at: "2026-01-01T00:00:00Z".to_owned(),
            expires_at: Some("2030-01-01T00:00:00Z".to_owned()),
            requested_scope: Some("session".to_owned()),
            effective_scope: None,
            policy_revision: Some("policy-v1".to_owned()),
            backend: Some("brokered_in_process".to_owned()),
            cwd_relative: None,
            classification: None,
            execpolicy_family: None,
            execpolicy_digest: None,
        };
        let card = super::approval_card_value(snapshot);
        assert_eq!(card["server_id"], "writer");
        assert!(card["raw_tool_name"]
            .as_str()
            .is_some_and(|name| name.contains("[REDACTED]")));
        assert_eq!(card["mutation_scope"], "docs/out");
        assert_eq!(card["allowed_scopes"], json!(["once"]));
        let rendered = card.to_string();
        assert!(!rendered.contains("ghp_cardsecret"), "{rendered}");
        assert!(!rendered.contains("ghp_payloadsecret"), "{rendered}");
        assert!(!rendered.contains("ghp_actionsecret"), "{rendered}");
        assert!(!rendered.contains("ghp_reasonsecret"), "{rendered}");
        assert!(!rendered.contains("ghp_explainsecret"), "{rendered}");
        assert!(rendered.contains("[REDACTED]"), "{rendered}");
        assert!(!rendered.contains("redacted_shape"), "{rendered}");
    }
}
