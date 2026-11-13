//! Authenticated raw-byte transfers; the outer team ingress supplies the actor.
use crate::team_auth::TeamIngress;
use axum::{
    extract::{Path, Query, Request, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
    Extension, Json, Router,
};
use serde::Deserialize;
use tokio_stream::StreamExt;
use zen_agent_domain::{ActorContext, WorkspaceId};

pub(crate) fn limits_from_env() -> anyhow::Result<zen_agent_domain::WorkspaceFileLimits> {
    let mut limits = zen_agent_domain::WorkspaceFileLimits::default();
    for (name, value) in [
        ("ZEN_AGENT_WORKSPACE_FILE_BYTES", &mut limits.file_bytes),
        (
            "ZEN_AGENT_WORKSPACE_PRIVATE_BYTES",
            &mut limits.private_bytes,
        ),
        (
            "ZEN_AGENT_WORKSPACE_PROJECT_BYTES",
            &mut limits.project_bytes,
        ),
    ] {
        match std::env::var(name) {
            Ok(raw) => {
                *value = raw
                    .parse()
                    .map_err(|_| anyhow::anyhow!("workspace.invalid_file_limits"))?
            }
            Err(std::env::VarError::NotPresent) => (),
            Err(_) => anyhow::bail!("workspace.invalid_file_limits"),
        }
    }
    Ok(limits)
}

pub(crate) fn router() -> Router<TeamIngress> {
    Router::new()
        .route("/api/v1/workspaces/:id/files", get(list).post(upload))
        .route(
            "/api/v1/workspaces/:id/files/:file",
            get(metadata).delete(delete),
        )
        .route(
            "/api/v1/workspaces/:id/files/:file/versions/:version/content",
            get(content),
        )
}
fn error(error: anyhow::Error) -> Response {
    let code = error.to_string();
    let status = match code.as_str() {
        "workspace.not_found" => StatusCode::NOT_FOUND,
        "workspace.version_conflict" => StatusCode::CONFLICT,
        "workspace.file_too_large" | "workspace.quota_exceeded" => StatusCode::PAYLOAD_TOO_LARGE,
        "workspace.invalid_logical_path"
        | "workspace.version_invalid"
        | "workspace.content_length_mismatch" => StatusCode::BAD_REQUEST,
        _ => StatusCode::SERVICE_UNAVAILABLE,
    };
    let code = if status == StatusCode::SERVICE_UNAVAILABLE {
        "workspace.unavailable"
    } else {
        &code
    };
    (status, Json(serde_json::json!({"error":code}))).into_response()
}
fn service(
    ingress: &TeamIngress,
) -> anyhow::Result<
    &zen_agent_app::workspace::WorkspaceService<zen_agent_adapters::SqliteRuntimeStateStore>,
> {
    ingress
        .workspace_files
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("workspace.unavailable"))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Upload {
    logical_path: String,
    expected_version: Option<u64>,
}
async fn upload(
    State(ingress): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Path(id): Path<String>,
    Query(input): Query<Upload>,
    request: Request,
) -> Response {
    let result = async {
        let size = request
            .headers()
            .get("content-length")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<u64>().ok())
            .ok_or_else(|| anyhow::anyhow!("workspace.content_length_mismatch"))?;
        let stream = request
            .into_body()
            .into_data_stream()
            .map(|chunk| chunk.map_err(std::io::Error::other));
        service(&ingress)?
            .upload_file_stream(
                &actor,
                &WorkspaceId(id),
                &input.logical_path,
                input.expected_version,
                size,
                tokio_util::io::StreamReader::new(stream),
            )
            .await
    }
    .await;
    match result {
        Ok(file) => (StatusCode::CREATED, Json(file)).into_response(),
        Err(e) => error(e),
    }
}
async fn list(
    State(ingress): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Path(id): Path<String>,
) -> Response {
    let result = async {
        service(&ingress)?
            .list_files(&actor, &WorkspaceId(id))
            .await
    }
    .await;
    match result {
        Ok(files) => Json(files).into_response(),
        Err(e) => error(e),
    }
}
async fn metadata(
    State(ingress): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Path((id, file)): Path<(String, String)>,
) -> Response {
    let result = async {
        service(&ingress)?
            .list_files(&actor, &WorkspaceId(id))
            .await?
            .into_iter()
            .find(|f| f.file_id == file)
            .ok_or_else(|| anyhow::anyhow!("workspace.not_found"))
    }
    .await;
    match result {
        Ok(file) => Json(file).into_response(),
        Err(e) => error(e),
    }
}
async fn delete(
    State(ingress): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Path((id, file)): Path<(String, String)>,
) -> Response {
    let result = async {
        service(&ingress)?
            .delete_file(&actor, &WorkspaceId(id), &file)
            .await
    }
    .await;
    match result {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => error(e),
    }
}
async fn content(
    State(ingress): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Path((id, file, version)): Path<(String, String, u64)>,
) -> Response {
    let result = async {
        service(&ingress)?
            .read_file_version(&actor, &WorkspaceId(id), &file, version)
            .await
    }
    .await;
    match result {
        Ok(bytes) => (
            [
                ("content-type", "application/octet-stream"),
                ("content-disposition", "attachment"),
            ],
            bytes,
        )
            .into_response(),
        Err(e) => error(e),
    }
}
