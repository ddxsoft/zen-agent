use std::collections::{HashMap, HashSet};

use axum::{
    extract::{
        rejection::{PathRejection, QueryRejection},
        Path, Query, State,
    },
    http::StatusCode,
    Json,
};
use serde_json::{json, Value};
use zen_agent_app::{
    ListWorkspaceFilesInput, ReadWorkspaceFileInput, SearchWorkspaceFilesInput,
    WorkspaceBrowserError, WORKSPACE_FILE_CONTENT_TRUST,
};

use super::{
    error::WorkbenchApiError,
    sessions::require_session,
    WorkbenchState,
};

const WORKBENCH_SCHEMA_VERSION: &str = "zen.workbench/v1";

fn map_browser_error(error: WorkspaceBrowserError) -> WorkbenchApiError {
    match error {
        WorkspaceBrowserError::InvalidInput => WorkbenchApiError::invalid_input(),
        WorkspaceBrowserError::NotFound => WorkbenchApiError::not_found(),
        WorkspaceBrowserError::Forbidden => {
            WorkbenchApiError::forbidden("workspace file access is not available")
        }
        WorkspaceBrowserError::PathForbidden => WorkbenchApiError::new(
            StatusCode::FORBIDDEN,
            "workbench.path_forbidden",
            "workspace path is not permitted",
            false,
        ),
        WorkspaceBrowserError::SensitivePathDenied => WorkbenchApiError::new(
            StatusCode::FORBIDDEN,
            "workbench.sensitive_path_denied",
            "workspace path is sensitive and cannot be read",
            false,
        ),
        WorkspaceBrowserError::Unavailable => WorkbenchApiError::unavailable(),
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

fn parse_bool_flag(
    value: Option<&String>,
    default: bool,
) -> Result<bool, WorkbenchApiError> {
    match value.map(String::as_str) {
        None => Ok(default),
        Some("true") => Ok(true),
        Some("false") => Ok(false),
        Some(_) => Err(WorkbenchApiError::invalid_input()),
    }
}

pub(crate) async fn list_files(
    State(state): State<WorkbenchState>,
    path: Result<Path<String>, PathRejection>,
    query: Result<Query<Vec<(String, String)>>, QueryRejection>,
) -> Result<Json<Value>, WorkbenchApiError> {
    let Path(session_id) = path.map_err(|_| WorkbenchApiError::invalid_input())?;
    let Query(params) = query.map_err(|_| WorkbenchApiError::invalid_input())?;
    let query = parse_query_keys(params, &["path", "depth", "limit"])?;
    let relative_path = query
        .get("path")
        .cloned()
        .unwrap_or_else(|| ".".to_owned());
    let depth = parse_bounded_usize(query.get("depth"), 2, 1, 4)?;
    let limit = parse_bounded_usize(query.get("limit"), 200, 1, 500)?;
    let (uuid, _) = require_session(&state, &session_id).await?;
    let list = state
        .app
        .list_session_workspace_files(ListWorkspaceFilesInput {
            session_id: uuid.to_string(),
            path: relative_path,
            depth,
            limit,
        })
        .await
        .map_err(map_browser_error)?;
    Ok(Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "session_id": uuid.to_string(),
        "root_path": list.root_path,
        "entries": list
            .entries
            .into_iter()
            .map(|entry| json!({
                "path": entry.path,
                "kind": entry.kind,
                "size_bytes": entry.size_bytes,
                "modified_at": entry.modified_at,
            }))
            .collect::<Vec<_>>(),
        "truncated": list.truncated,
    })))
}

pub(crate) async fn read_file_content(
    State(state): State<WorkbenchState>,
    path: Result<Path<String>, PathRejection>,
    query: Result<Query<Vec<(String, String)>>, QueryRejection>,
) -> Result<Json<Value>, WorkbenchApiError> {
    let Path(session_id) = path.map_err(|_| WorkbenchApiError::invalid_input())?;
    let Query(params) = query.map_err(|_| WorkbenchApiError::invalid_input())?;
    let query = parse_query_keys(params, &["path", "offset_bytes", "limit_bytes"])?;
    let relative_path = query
        .get("path")
        .cloned()
        .ok_or_else(WorkbenchApiError::invalid_input)?;
    let offset_bytes = match query.get("offset_bytes") {
        None => 0,
        Some(raw) => raw
            .parse::<u64>()
            .map_err(|_| WorkbenchApiError::invalid_input())?,
    };
    let limit_bytes = parse_bounded_usize(query.get("limit_bytes"), 32_768, 1, 65_536)?;
    let (uuid, _) = require_session(&state, &session_id).await?;
    let slice = state
        .app
        .read_session_workspace_file(ReadWorkspaceFileInput {
            session_id: uuid.to_string(),
            path: relative_path,
            offset_bytes,
            limit_bytes,
        })
        .await
        .map_err(map_browser_error)?;
    Ok(Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "session_id": uuid.to_string(),
        "path": slice.path,
        "binary": slice.binary,
        "total_bytes": slice.total_bytes,
        "offset_bytes": slice.offset_bytes,
        "next_offset_bytes": slice.next_offset_bytes,
        "eof": slice.eof,
        "content": slice.content,
        "content_trust": WORKSPACE_FILE_CONTENT_TRUST,
    })))
}

pub(crate) async fn search_files(
    State(state): State<WorkbenchState>,
    path: Result<Path<String>, PathRejection>,
    query: Result<Query<Vec<(String, String)>>, QueryRejection>,
) -> Result<Json<Value>, WorkbenchApiError> {
    let Path(session_id) = path.map_err(|_| WorkbenchApiError::invalid_input())?;
    let Query(params) = query.map_err(|_| WorkbenchApiError::invalid_input())?;
    let query = parse_query_keys(params, &["q", "path", "case_sensitive", "limit"])?;
    let search_query = query
        .get("q")
        .cloned()
        .ok_or_else(WorkbenchApiError::invalid_input)?;
    let relative_path = query
        .get("path")
        .cloned()
        .unwrap_or_else(|| ".".to_owned());
    let case_sensitive = parse_bool_flag(query.get("case_sensitive"), false)?;
    let limit = parse_bounded_usize(query.get("limit"), 50, 1, 100)?;
    let (uuid, _) = require_session(&state, &session_id).await?;
    let result = state
        .app
        .search_session_workspace_files(SearchWorkspaceFilesInput {
            session_id: uuid.to_string(),
            query: search_query,
            path: relative_path,
            case_sensitive,
            limit,
        })
        .await
        .map_err(map_browser_error)?;
    Ok(Json(json!({
        "schema_version": WORKBENCH_SCHEMA_VERSION,
        "session_id": uuid.to_string(),
        "query": result.query,
        "matches": result
            .matches
            .into_iter()
            .map(|entry| json!({
                "path": entry.path,
                "line_number": entry.line_number,
                "line_preview": entry.line_preview,
            }))
            .collect::<Vec<_>>(),
        "truncated": result.truncated,
        "content_trust": WORKSPACE_FILE_CONTENT_TRUST,
    })))
}

#[cfg(test)]
mod tests {
    use axum::http::{Method, StatusCode};
    use serde_json::json;

    use super::super::test_support::{call, fixture};

    async fn create_session(router: &axum::Router) -> String {
        let (status, _, body) = call(
            router,
            Method::POST,
            "/api/workbench/v1/sessions",
            Some(&json!({})),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        body["session_id"].as_str().expect("session_id").to_owned()
    }

    async fn fixture_with_files() -> (axum::Router, String, tempfile::TempDir) {
        let (router, app, _state) = fixture().await;
        let session_id = create_session(&router).await;
        let snapshot = app
            .session()
            .get_session(session_id.clone())
            .await
            .expect("session lookup")
            .expect("session snapshot");
        let root = snapshot.authorization_root;
        std::fs::create_dir_all(root.join("src")).expect("src dir");
        std::fs::create_dir_all(root.join(".zen-agent/runtime")).expect("zen-agent dir");
        std::fs::write(root.join("hello.txt"), "你好世界\nhello world\nsecond line\n").expect("hello");
        std::fs::write(root.join("src/main.rs"), "fn main() { println!(\"Hello\"); }\n")
            .expect("main.rs");
        std::fs::write(root.join(".env"), "NEEDLE_SECRET_999\n").expect(".env");
        std::fs::write(
            root.join(".zen-agent/runtime/workbench.json"),
            "NEEDLE_SECRET_999",
        )
        .expect("workbench.json");
        std::fs::write(root.join(".zen-agent/programs.toml"), "programs = []").expect("programs");
        let dir = tempfile::tempdir().expect("tempdir");
        (router, session_id, dir)
    }

    #[tokio::test]
    async fn workbench_files_list_content_and_search_roundtrip() {
        let (router, session_id, _dir) = fixture_with_files().await;

        let (status, _, body) = call(
            &router,
            Method::GET,
            &format!("/api/workbench/v1/sessions/{session_id}/files?path=.&depth=3&limit=100"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["schema_version"], "zen.workbench/v1");
        assert_eq!(body["session_id"], session_id.as_str());
        assert_eq!(body["root_path"], ".");
        let entries = body["entries"].as_array().expect("entries");
        let paths: Vec<&str> = entries
            .iter()
            .filter_map(|entry| entry["path"].as_str())
            .collect();
        assert!(paths.contains(&"hello.txt"), "{paths:?}");
        assert!(paths.contains(&"src/main.rs"), "{paths:?}");
        for excluded in [
            ".env",
            ".env.local",
            ".zen-agent/programs.toml",
            ".zen-agent/runtime/workbench.json",
        ] {
            assert!(!paths.contains(&excluded), "{excluded} leaked: {paths:?}");
        }
        for path in &paths {
            assert!(!path.starts_with('/'));
            assert!(!path.contains('\\'));
            assert!(!path.contains("workspace"), "host root leaked: {path}");
        }
        let main_rs = entries
            .iter()
            .find(|entry| entry["path"] == "src/main.rs")
            .expect("src/main.rs entry");
        assert_eq!(main_rs["kind"], "file");
        assert!(main_rs["size_bytes"].as_u64().is_some());

        let (status, _, body) = call(
            &router,
            Method::GET,
            &format!(
                "/api/workbench/v1/sessions/{session_id}/files/content?path=hello.txt"
            ),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["schema_version"], "zen.workbench/v1");
        assert_eq!(body["session_id"], session_id.as_str());
        assert_eq!(body["path"], "hello.txt");
        assert_eq!(body["binary"], false);
        assert_eq!(body["content"], "你好世界\nhello world\nsecond line\n");
        assert_eq!(body["content_trust"], "untrusted_workspace_content");
        assert_eq!(body["eof"], true);
        assert_eq!(body["offset_bytes"], 0);
        assert_eq!(body["next_offset_bytes"], body["total_bytes"]);

        let (status, _, body) = call(
            &router,
            Method::GET,
            &format!(
                "/api/workbench/v1/sessions/{session_id}/files/content?path=hello.txt&offset_bytes=1&limit_bytes=1"
            ),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["content"], "好");
        assert!(body["next_offset_bytes"].as_u64().unwrap() > 1);
        assert_eq!(body["content_trust"], "untrusted_workspace_content");

        let (status, _, body) = call(
            &router,
            Method::GET,
            &format!("/api/workbench/v1/sessions/{session_id}/files/search?q=hello"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["schema_version"], "zen.workbench/v1");
        assert_eq!(body["session_id"], session_id.as_str());
        assert_eq!(body["query"], "hello");
        assert_eq!(body["content_trust"], "untrusted_workspace_content");
        assert_eq!(body["truncated"], false);
        let matches = body["matches"].as_array().expect("matches");
        assert_eq!(matches.len(), 2, "{matches:?}");
        assert!(matches[0]["path"] == "hello.txt" || matches[0]["path"] == "src/main.rs");
        assert!(matches[1]["path"] == "hello.txt" || matches[1]["path"] == "src/main.rs");
        for entry in matches {
            assert!(entry["line_number"].as_u64().is_some());
            assert!(entry["line_preview"].as_str().is_some());
        }

        let (status, _, body) = call(
            &router,
            Method::GET,
            &format!(
                "/api/workbench/v1/sessions/{session_id}/files/search?q=NEEDLE_SECRET_999"
            ),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["matches"].as_array().expect("matches").len(), 0);
    }

    #[tokio::test]
    async fn workbench_files_maps_sensitive_to_403_traversal_and_duplicate_query_to_400_and_missing_to_404() {
        let (router, session_id, _dir) = fixture_with_files().await;

        for sensitive in [
            ".env",
            ".zen-agent/runtime/workbench.json",
            ".zen-agent/programs.toml",
        ] {
            let (status, _, body) = call(
                &router,
                Method::GET,
                &format!(
                    "/api/workbench/v1/sessions/{session_id}/files/content?path={sensitive}"
                ),
                None,
            )
            .await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{sensitive}: {body}");
            assert_eq!(body["schema_version"], "zen.workbench.error/v1");
            assert_eq!(body["error"], "workbench.sensitive_path_denied");
        }

        for bad_path in ["..", "src/../../etc", "file.txt::$DATA", "CON"] {
            let (status, _, body) = call(
                &router,
                Method::GET,
                &format!(
                    "/api/workbench/v1/sessions/{session_id}/files/content?path={bad_path}"
                ),
                None,
            )
            .await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{bad_path}: {body}");
            assert_eq!(body["error"], "workbench.invalid_input");
        }

        for path in [
            format!("/api/workbench/v1/sessions/{session_id}/files?path=a&path=b"),
            format!("/api/workbench/v1/sessions/{session_id}/files?unknown=1"),
            format!("/api/workbench/v1/sessions/{session_id}/files?depth=9"),
            format!("/api/workbench/v1/sessions/{session_id}/files?limit=0"),
            format!("/api/workbench/v1/sessions/{session_id}/files/content?path=hello.txt&path=other.txt"),
            format!("/api/workbench/v1/sessions/{session_id}/files/content?path=hello.txt&limit_bytes=0"),
            format!("/api/workbench/v1/sessions/{session_id}/files/content?path=hello.txt&offset_bytes=x"),
            format!("/api/workbench/v1/sessions/{session_id}/files/search?q=a&q=b"),
            format!("/api/workbench/v1/sessions/{session_id}/files/search?q=a&limit=101"),
            format!("/api/workbench/v1/sessions/{session_id}/files/search?q=a&case_sensitive=maybe"),
            format!("/api/workbench/v1/sessions/{session_id}/files/search?q="),
            format!("/api/workbench/v1/sessions/{session_id}/files/search?path=."),
            format!("/api/workbench/v1/sessions/{session_id}/files/content"),
        ] {
            let (status, _, body) = call(&router, Method::GET, &path, None).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{path}: {body}");
            assert_eq!(body["error"], "workbench.invalid_input");
        }

        let missing_session = "00000000-0000-0000-0000-000000000000";
        for path in [
            format!("/api/workbench/v1/sessions/{missing_session}/files"),
            format!("/api/workbench/v1/sessions/{missing_session}/files/content?path=hello.txt"),
            format!("/api/workbench/v1/sessions/{missing_session}/files/search?q=hello"),
        ] {
            let (status, _, body) = call(&router, Method::GET, &path, None).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{path}: {body}");
            assert_eq!(body["error"], "workbench.not_found");
        }
    }
}
