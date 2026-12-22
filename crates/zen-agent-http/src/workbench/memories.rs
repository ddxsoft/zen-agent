use std::collections::{HashMap, HashSet};

use axum::{
    extract::{
        rejection::{PathRejection, QueryRejection},
        Path, Query, State,
    },
    http::StatusCode,
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use zen_agent_app::{
    build_bootstrap_workspace, ListWorkbenchMemoriesInput, MemoryOnDemandRecallInput,
    RememberWorkbenchMemoryInput, WorkbenchMemorySnapshot,
};

use super::{
    error::{WorkbenchApiError, WorkbenchJson},
    WorkbenchState,
};

const WORKBENCH_SCHEMA_VERSION: &str = "zen.workbench/v1";
const DEFAULT_RECALL_LIMIT: usize = 10;
const MAX_RECALL_LIMIT: usize = 20;
const DEFAULT_RECALL_CHAR_BUDGET: usize = 4096;
const MAX_RECALL_CHAR_BUDGET: usize = 8192;

fn map_memory_error(error: impl std::fmt::Display) -> WorkbenchApiError {
    let message = error.to_string();
    let code = message.split(':').next().unwrap_or(&message).trim();
    match code {
        "memory.team_edition_denied" | "team.retrieval.denied" => {
            WorkbenchApiError::forbidden("memory workbench is not available")
        }
        "memory.not_found" | "memory.session_not_found" | "session not found" => {
            WorkbenchApiError::not_found()
        }
        "memory.workspace_invalid"
        | "memory.limit_invalid"
        | "memory.session_id_invalid"
        | "memory.title_invalid"
        | "memory.content_invalid"
        | "memory.external_scope_invalid"
        | "memory.authority_level_invalid"
        | "memory.scope_invalid"
        | "memory.memory_id_invalid" => WorkbenchApiError::invalid_input(),
        other if other.contains("denied") => {
            WorkbenchApiError::forbidden("memory workbench is denied")
        }
        _ => {
            tracing::warn!(reason = %message, "workbench memory operation failed");
            WorkbenchApiError::unavailable()
        }
    }
}

fn parse_query_keys(
    params: Vec<(String, String)>,
    allowed: &[&str],
) -> Result<HashMap<String, String>, WorkbenchApiError> {
    let mut seen = HashSet::new();
    let mut values = HashMap::new();
    for (key, value) in params {
        if !allowed.contains(&key.as_str()) || !seen.insert(key.clone()) {
            return Err(WorkbenchApiError::invalid_input());
        }
        values.insert(key, value);
    }
    Ok(values)
}

fn parse_bounded_usize(
    value: Option<&String>,
    default: usize,
    min: usize,
    max: usize,
) -> Result<usize, WorkbenchApiError> {
    match value {
        None => Ok(default),
        Some(raw) => raw
            .parse::<usize>()
            .ok()
            .filter(|parsed| (min..=max).contains(parsed))
            .ok_or_else(WorkbenchApiError::invalid_input),
    }
}

fn memory_snapshot_json(snapshot: WorkbenchMemorySnapshot) -> Value {
    json!({
        "memory_id": snapshot.memory_id,
        "workspace_id": snapshot.workspace_id,
        "scope": snapshot.scope,
        "session_id": snapshot.session_id,
        "title": snapshot.title,
        "content": snapshot.content,
        "authority_level": snapshot.authority_level,
        "external_scope": snapshot.external_scope,
        "created_at": snapshot.created_at,
        "updated_at": snapshot.updated_at,
    })
}

pub(crate) async fn list_memories(
    State(state): State<WorkbenchState>,
    query: Result<Query<Vec<(String, String)>>, QueryRejection>,
) -> Result<Json<Value>, WorkbenchApiError> {
    let Query(params) = query.map_err(|_| WorkbenchApiError::invalid_input())?;
    let query = parse_query_keys(
        params,
        &["workspace_id", "session_id", "scope", "external_scope", "limit"],
    )?;
    let limit = parse_bounded_usize(query.get("limit"), 50, 1, 200)?;
    let list = state
        .app
        .list_workbench_memories(ListWorkbenchMemoriesInput {
            workspace_id: query.get("workspace_id").cloned(),
            session_id: query.get("session_id").cloned(),
            scope: query.get("scope").cloned(),
            external_scope: query.get("external_scope").cloned(),
            limit,
        })
        .await
        .map_err(map_memory_error)?;
    Ok(Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "items": list
            .items
            .into_iter()
            .map(memory_snapshot_json)
            .collect::<Vec<_>>(),
        "truncated": list.truncated,
    })))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RememberMemoryBody {
    scope: String,
    #[serde(default)]
    workspace_id: Option<String>,
    #[serde(default)]
    session_id: Option<String>,
    title: String,
    content: String,
    #[serde(default)]
    authority_level: Option<String>,
    #[serde(default)]
    external_scope: Option<String>,
}

pub(crate) async fn remember_memory(
    State(state): State<WorkbenchState>,
    WorkbenchJson(body): WorkbenchJson<RememberMemoryBody>,
) -> Result<(StatusCode, Json<Value>), WorkbenchApiError> {
    let snapshot = state
        .app
        .remember_workbench_memory(RememberWorkbenchMemoryInput {
            scope: body.scope,
            workspace_id: body.workspace_id,
            session_id: body.session_id,
            title: body.title,
            content: body.content,
            authority_level: body.authority_level,
            external_scope: body.external_scope,
        })
        .await
        .map_err(map_memory_error)?;
    Ok((
        StatusCode::CREATED,
        Json(json!({
            "schema_version": WORKBENCH_SCHEMA_VERSION,
            "item": memory_snapshot_json(snapshot),
        })),
    ))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RecallMemoriesBody {
    query_text: String,
    #[serde(default)]
    workspace_id: Option<String>,
    #[serde(default)]
    session_id: Option<String>,
    #[serde(default)]
    scopes: Option<Vec<String>>,
    #[serde(default)]
    external_scope: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
    #[serde(default)]
    min_score: Option<u32>,
    #[serde(default)]
    char_budget: Option<usize>,
}

pub(crate) async fn recall_memories(
    State(state): State<WorkbenchState>,
    WorkbenchJson(body): WorkbenchJson<RecallMemoriesBody>,
) -> Result<Json<Value>, WorkbenchApiError> {
    if body.query_text.trim().is_empty() || body.query_text.chars().count() > 512 {
        return Err(WorkbenchApiError::invalid_input());
    }
    let scopes = match body.scopes {
        Some(scopes) if !scopes.is_empty() => scopes,
        Some(_) => return Err(WorkbenchApiError::invalid_input()),
        None => {
            if body.session_id.is_some() {
                vec![
                    "USER".to_owned(),
                    "WORKSPACE".to_owned(),
                    "SESSION".to_owned(),
                ]
            } else {
                vec!["USER".to_owned(), "WORKSPACE".to_owned()]
            }
        }
    };
    if scopes
        .iter()
        .any(|scope| !matches!(scope.as_str(), "USER" | "WORKSPACE" | "SESSION"))
    {
        return Err(WorkbenchApiError::invalid_input());
    }
    if scopes.iter().any(|scope| scope == "SESSION") && body.session_id.is_none() {
        return Err(WorkbenchApiError::invalid_input());
    }
    if let Some(session_id) = body.session_id.as_deref() {
        if uuid::Uuid::parse_str(session_id).is_err() {
            return Err(WorkbenchApiError::invalid_input());
        }
    }
    let limit = body.limit.unwrap_or(DEFAULT_RECALL_LIMIT);
    if !(1..=MAX_RECALL_LIMIT).contains(&limit) {
        return Err(WorkbenchApiError::invalid_input());
    }
    let char_budget = body.char_budget.unwrap_or(DEFAULT_RECALL_CHAR_BUDGET);
    if !(1..=MAX_RECALL_CHAR_BUDGET).contains(&char_budget) {
        return Err(WorkbenchApiError::invalid_input());
    }
    let projection = state
        .app
        .recall_workbench_memory(MemoryOnDemandRecallInput {
            workspace_id: body
                .workspace_id
                .unwrap_or_else(|| build_bootstrap_workspace().0),
            session_id: body.session_id,
            query_text: body.query_text,
            scopes,
            limit,
            min_score: body.min_score,
            char_budget,
            external_scope: body.external_scope,
        })
        .await
        .map_err(map_memory_error)?;
    Ok(Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "state": projection.state,
        "reason": projection.reason,
        "summary": projection.summary,
        "citations": projection.citations,
    })))
}

pub(crate) async fn delete_memory(
    State(state): State<WorkbenchState>,
    path: Result<Path<String>, PathRejection>,
) -> Result<Json<Value>, WorkbenchApiError> {
    let Path(memory_id) = path.map_err(|_| WorkbenchApiError::invalid_input())?;
    let deleted = state
        .app
        .delete_workbench_memory(memory_id.clone())
        .await
        .map_err(map_memory_error)?;
    Ok(Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "memory_id": memory_id,
        "deleted": deleted,
    })))
}

#[cfg(test)]
mod tests {
    use axum::http::{Method, StatusCode};
    use serde_json::json;
    use zen_agent_app::RememberWorkbenchMemoryInput;

    use super::super::test_support::{call, fixture};

    #[tokio::test]
    async fn workbench_memories_crud_and_scoped_recall_roundtrip() {
        let (router, app, _state) = fixture().await;

        let (status, _, body) = call(
            &router,
            Method::POST,
            "/api/workbench/v1/memories",
            Some(&json!({
                "scope": "WORKSPACE",
                "title": "Demo memory",
                "content": "remember alphaonly token",
                "authority_level": "verified_snapshot",
                "external_scope": "project:demo"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        assert_eq!(body["schema_version"], "zen.workbench/v1");
        let item = &body["item"];
        assert_eq!(item["scope"], "WORKSPACE");
        assert_eq!(item["authority_level"], "verified_snapshot");
        assert_eq!(item["external_scope"], "project:demo");
        assert!(item["created_at"].as_str().is_some_and(|value| !value.is_empty()));
        assert!(item["updated_at"].as_str().is_some_and(|value| !value.is_empty()));
        let memory_id = item["memory_id"].as_str().expect("memory_id").to_owned();

        let (status, _, body) = call(
            &router,
            Method::POST,
            "/api/workbench/v1/memories",
            Some(&json!({
                "scope": "WORKSPACE",
                "title": "Other memory",
                "content": "remember betaonly token",
                "external_scope": "project:other"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");

        let (status, _, body) = call(
            &router,
            Method::GET,
            "/api/workbench/v1/memories?external_scope=project:demo",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["schema_version"], "zen.workbench/v1");
        assert_eq!(body["truncated"], false);
        let items = body["items"].as_array().expect("items");
        let demo = items
            .iter()
            .find(|entry| entry["memory_id"] == memory_id.as_str())
            .expect("demo memory listed");
        assert_eq!(demo["scope"], "WORKSPACE");
        assert_eq!(demo["external_scope"], "project:demo");
        assert!(demo["created_at"].as_str().is_some_and(|value| !value.is_empty()));
        assert!(demo["updated_at"].as_str().is_some_and(|value| !value.is_empty()));
        assert!(
            items.iter().all(|entry| entry["external_scope"] != "project:other"),
            "{items:?}"
        );

        let (status, _, body) = call(
            &router,
            Method::GET,
            "/api/workbench/v1/memories",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let unscoped_items = body["items"].as_array().expect("items");
        assert!(
            unscoped_items
                .iter()
                .all(|entry| entry["external_scope"].is_null()),
            "{unscoped_items:?}"
        );

        let (status, _, body) = call(
            &router,
            Method::POST,
            "/api/workbench/v1/memories/recall",
            Some(&json!({
                "query_text": "alphaonly",
                "scopes": ["WORKSPACE"],
                "external_scope": "project:demo"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["schema_version"], "zen.workbench/v1");
        assert_eq!(body["state"], "ok");
        assert_eq!(body["reason"], "matched");
        assert!(body["summary"].is_string());
        let citations = body["citations"].as_array().expect("citations");
        assert!(
            citations
                .iter()
                .any(|citation| citation["memory_id"] == memory_id.as_str()),
            "{citations:?}"
        );

        let (status, _, body) = call(
            &router,
            Method::POST,
            "/api/workbench/v1/memories/recall",
            Some(&json!({
                "query_text": "alphaonly",
                "scopes": ["WORKSPACE"],
                "external_scope": "project:other"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(
            body["citations"].as_array().expect("citations").is_empty(),
            "{body}"
        );

        let (status, _, body) = call(
            &router,
            Method::DELETE,
            &format!("/api/workbench/v1/memories/{memory_id}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["schema_version"], "zen.workbench/v1");
        assert_eq!(body["memory_id"], memory_id.as_str());
        assert_eq!(body["deleted"], true);

        let (status, _, body) = call(
            &router,
            Method::GET,
            "/api/workbench/v1/memories?external_scope=project:demo",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(
            !body["items"]
                .as_array()
                .expect("items")
                .iter()
                .any(|entry| entry["memory_id"] == memory_id.as_str()),
            "{body}"
        );

        let (status, _, body) = call(
            &router,
            Method::POST,
            "/api/workbench/v1/memories/recall",
            Some(&json!({
                "query_text": "alphaonly",
                "scopes": ["WORKSPACE"],
                "external_scope": "project:demo"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(
            body["citations"].as_array().expect("citations").is_empty(),
            "{body}"
        );

        let foreign = app
            .memory()
            .remember_memory_with_metadata(RememberWorkbenchMemoryInput {
                scope: "WORKSPACE".to_owned(),
                workspace_id: Some("other-workspace".to_owned()),
                session_id: None,
                title: "Foreign".to_owned(),
                content: "foreign body".to_owned(),
                authority_level: None,
                external_scope: None,
            })
            .await
            .expect("foreign memory");
        let (status, _, body) = call(
            &router,
            Method::DELETE,
            &format!("/api/workbench/v1/memories/{}", foreign.memory_id),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
        assert_eq!(body["error"], "workbench.not_found");
    }

    #[tokio::test]
    async fn workbench_memories_validates_inputs_session_scope_and_404() {
        let (router, _app, _state) = fixture().await;

        for path in [
            "/api/workbench/v1/memories?scope=SESSION",
            "/api/workbench/v1/memories?scope=SESSION&session_id=not-a-uuid",
            "/api/workbench/v1/memories?limit=0",
            "/api/workbench/v1/memories?limit=201",
            "/api/workbench/v1/memories?limit=1&limit=2",
            "/api/workbench/v1/memories?unknown=1",
            "/api/workbench/v1/memories?external_scope=../Bad",
            "/api/workbench/v1/memories?scope=GLOBAL",
        ] {
            let (status, _, body) = call(&router, Method::GET, path, None).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{path}: {body}");
            assert_eq!(body["schema_version"], "zen.workbench.error/v1");
            assert_eq!(body["error"], "workbench.invalid_input");
        }

        for payload in [
            json!({"scope": "WORKSPACE", "title": "t", "content": "c", "extra": 1}),
            json!({"scope": "GLOBAL", "title": "t", "content": "c"}),
            json!({"scope": "WORKSPACE", "title": "t".repeat(201), "content": "c"}),
            json!({"scope": "WORKSPACE", "title": "t", "content": "c".repeat(8193)}),
            json!({"scope": "SESSION", "title": "t", "content": "c"}),
            json!({"scope": "WORKSPACE", "title": "t", "content": "c", "external_scope": "../Bad"}),
            json!({"scope": "WORKSPACE", "title": "t", "content": "c", "authority_level": "trusted"}),
        ] {
            let (status, _, body) = call(
                &router,
                Method::POST,
                "/api/workbench/v1/memories",
                Some(&payload),
            )
            .await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{payload}: {body}");
            assert_eq!(body["error"], "workbench.invalid_input");
        }

        for payload in [
            json!({"query_text": "alpha", "scopes": [], "extra": 1}),
            json!({"query_text": "   ", "scopes": ["WORKSPACE"]}),
            json!({"query_text": "x".repeat(513), "scopes": ["WORKSPACE"]}),
            json!({"query_text": "alpha", "scopes": ["GLOBAL"]}),
            json!({"query_text": "alpha", "scopes": ["SESSION"]}),
            json!({"query_text": "alpha", "scopes": ["WORKSPACE"], "session_id": "not-a-uuid"}),
            json!({"query_text": "alpha", "scopes": ["WORKSPACE"], "limit": 21}),
            json!({"query_text": "alpha", "scopes": ["WORKSPACE"], "char_budget": 0}),
            json!({"query_text": "alpha", "scopes": ["WORKSPACE"], "external_scope": "../Bad"}),
        ] {
            let (status, _, body) = call(
                &router,
                Method::POST,
                "/api/workbench/v1/memories/recall",
                Some(&payload),
            )
            .await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{payload}: {body}");
            assert_eq!(body["error"], "workbench.invalid_input");
        }

        let (status, _, body) = call(
            &router,
            Method::DELETE,
            "/api/workbench/v1/memories/00000000-0000-0000-0000-000000000000",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
        assert_eq!(body["error"], "workbench.not_found");

        let (status, _, body) = call(
            &router,
            Method::DELETE,
            "/api/workbench/v1/memories/not-a-uuid",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(body["error"], "workbench.invalid_input");
    }
}
