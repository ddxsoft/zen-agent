use std::collections::HashSet;

use axum::{
    extract::{
        rejection::{PathRejection, QueryRejection},
        Path, Query, State,
    },
    Json,
};
use serde_json::{json, Value};
use zen_agent_app::ApprovalRequestSnapshot;

use super::{
    error::WorkbenchApiError,
    sessions::{map_app_error, require_session},
    WorkbenchState,
};

const WORKBENCH_SCHEMA_VERSION: &str = "zen.workbench/v1";

fn approval_card_value(snapshot: ApprovalRequestSnapshot) -> Value {
    let sandbox = snapshot.sandbox_approval.as_ref();
    let allowed_scopes: Vec<String> = sandbox
        .map(|sandbox| {
            sandbox
                .legal_scopes
                .iter()
                .map(|scope| scope.as_str().to_owned())
                .collect()
        })
        .filter(|scopes: &Vec<String>| !scopes.is_empty())
        .unwrap_or_else(|| vec!["once".to_owned()]);
    let expires_at = snapshot
        .expires_at
        .clone()
        .or_else(|| sandbox.map(|sandbox| sandbox.expires_at.clone()));
    let risks = sandbox
        .map(|sandbox| sandbox.risks.clone())
        .unwrap_or_default();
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
    json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "approval_request_id": snapshot.approval_request_id,
        "task_id": snapshot.task_id,
        "session_id": snapshot.session_id,
        "turn_id": snapshot.turn_id,
        "tool_call_id": snapshot.tool_call_id,
        "approval_state": snapshot.approval_state,
        "requested_action": snapshot.requested_action,
        "reason": snapshot.reason,
        "resolution_note": snapshot.resolution_note,
        "command": command,
        "path": path,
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
        "operator_explanation": snapshot.operator_explanation,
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
    let snapshot = state
        .app
        .task()
        .get_approval_request(approval_id)
        .await
        .map_err(map_app_error)?
        .ok_or_else(WorkbenchApiError::not_found)?;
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
            json!({
                "remembered_approval_id": decision.remembered_approval_id,
                "profile_id": decision.profile_id,
                "pattern_key": decision.pattern_key,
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
}
