//! Authenticated raw-byte transfers; the outer team ingress supplies the actor.
use crate::team_auth::TeamIngress;
use axum::{
    extract::{Path, Query, Request, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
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
        .route("/api/v1/workspaces/:id/files/:file/versions", get(versions))
        .route(
            "/api/v1/workspaces/:id/files/:file/versions/:version/content",
            get(content),
        )
        .route("/api/v1/workspaces/:id/sessions", post(create_session))
        .route("/api/v1/artifacts/:id/content", get(artifact_content))
        .route(
            "/api/v1/projects/:project/documents/:document/versions/:version/content",
            get(project_content),
        )
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum SelectedInput {
    WorkspaceFile {
        file_id: String,
        version: u64,
        target_path: String,
    },
    Artifact {
        artifact_id: String,
        target_path: String,
    },
    ProjectDocument {
        project_id: zen_agent_domain::ProjectId,
        document_id: String,
        version: u64,
        target_path: String,
    },
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateSession {
    #[serde(default)]
    inputs: Vec<SelectedInput>,
}

async fn create_session(
    State(ingress): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Path(id): Path<String>,
    Json(input): Json<CreateSession>,
) -> Response {
    use zen_agent_domain::SessionInput;
    let result=async {
        anyhow::ensure!(input.inputs.len()<=100,"session.too_many_inputs");
        let service=service(&ingress)?;
        let workspace=WorkspaceId(id);
        // Resolve fixed hashes on the server. The request never supplies byte locations.
        let mut inputs=Vec::new();
        for source in input.inputs {
            inputs.push(match source {
                SelectedInput::WorkspaceFile {file_id,version,target_path} => {
                    // Reading authenticates this workspace and fixed version, including retained versions.
                    let bytes=service.read_file_version(&actor,&workspace,&file_id,version).await?;
                    use sha2::{Digest,Sha256};
                    SessionInput::WorkspaceFile {file_id,version,target_path,sha256:format!("{:x}",Sha256::digest(&bytes))}
                },
                SelectedInput::Artifact {artifact_id,target_path} => {
                    let file=service.artifact_metadata(&actor,&artifact_id).await?;
                    SessionInput::Artifact {artifact_id,target_path,sha256:file.sha256}
                },
                SelectedInput::ProjectDocument {project_id,document_id,version,target_path} => {
                    let file=service.project_document_version(&actor,&project_id,&document_id,version).await?;
                    SessionInput::ProjectDocument {project_id,document_id,version,target_path,sha256:file.sha256}
                },
            });
        }
        let session = service
            .create_and_prepare_session(&actor, Some(&workspace), None, &inputs)
            .await?;
        Ok::<_,anyhow::Error>(serde_json::json!({"session_id":session.session_id.0.to_string(),"workspace_id":session.workspace_id,"state":"Ready"}))
    }.await;
    match result {
        Ok(value) => (StatusCode::CREATED, Json(value)).into_response(),
        Err(e) => error(e),
    }
}

enum DownloadScope {
    Workspace(WorkspaceId),
    Artifact(String),
    Project(zen_agent_domain::ProjectId, String, u64),
}

const STREAM_CHUNK_BYTES: usize = 64 * 1024;
const STREAM_RECHECK_TTL: std::time::Duration = std::time::Duration::from_secs(5);

async fn verify_download_authority(
    ingress: &TeamIngress,
    store: &std::sync::Arc<zen_agent_adapters::SqliteRuntimeStateStore>,
    actor: &ActorContext,
    token: &crate::team_auth::TeamTokenHash,
    scope: &DownloadScope,
) -> anyhow::Result<()> {
    token.require_current(store, actor).await?;
    match scope {
        DownloadScope::Workspace(id) => {
            let resources = zen_agent_app::team_resources::TeamResourceService::new(store.clone());
            anyhow::ensure!(
                resources.get_workspace(actor, id).await?.is_some(),
                "workspace.not_found"
            );
        }
        DownloadScope::Artifact(id) => {
            service(ingress)?.artifact_metadata(actor, id).await?;
        }
        DownloadScope::Project(project, document, version) => {
            service(ingress)?
                .project_document_version(actor, project, document, *version)
                .await?;
        }
    }
    Ok(())
}

fn attachment(
    ingress: TeamIngress,
    actor: ActorContext,
    token: crate::team_auth::TeamTokenHash,
    scope: DownloadScope,
    blob: zen_agent_adapters::workspace_storage::OpenedWorkspaceBlob,
) -> Response {
    let content_length = blob.size.to_string();
    let (sender, receiver) =
        tokio::sync::mpsc::channel::<Result<axum::body::Bytes, std::io::Error>>(1);
    tokio::spawn(async move {
        use sha2::{Digest, Sha256};
        use tokio::io::AsyncReadExt;
        use tokio::sync::broadcast::error::TryRecvError;

        let result: anyhow::Result<()> = async {
            let store = ingress
                .team_audit
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("workspace.unavailable"))?;
            let mut revocations = store.subscribe_revocations();
            verify_download_authority(&ingress, store, &actor, &token, &scope).await?;
            let mut last_verified = tokio::time::Instant::now();

            let mut file = blob.file;
            let mut hasher = Sha256::new();
            let mut buf = vec![0u8; STREAM_CHUNK_BYTES];
            let mut total = 0u64;
            let mut first_chunk = true;

            loop {
                let n = file.read(&mut buf).await?;
                if n == 0 {
                    break;
                }
                total += n as u64;
                anyhow::ensure!(total <= blob.size, "workspace.file_corrupt");
                hasher.update(&buf[..n]);

                // Wait for downstream backpressure or service shutdown before checking revocation signals.
                let permit = tokio::select! {
                    biased;
                    _ = ingress.shutdown_token.cancelled() => {
                        anyhow::bail!("workspace.download_shutdown");
                    }
                    permit = sender.reserve() => permit?,
                };

                let mut needs_recheck =
                    !first_chunk && last_verified.elapsed() >= STREAM_RECHECK_TTL;
                loop {
                    match revocations.try_recv() {
                        Ok(zen_agent_adapters::RevocationNotice::Token { token_hash }) => {
                            if token_hash == token.0 {
                                needs_recheck = true;
                            }
                        }
                        Ok(zen_agent_adapters::RevocationNotice::User { user_id }) => {
                            if user_id == actor.user_id() {
                                needs_recheck = true;
                            }
                        }
                        Ok(zen_agent_adapters::RevocationNotice::Governance)
                        | Err(TryRecvError::Lagged(_)) => {
                            needs_recheck = true;
                        }
                        Err(TryRecvError::Empty) | Err(TryRecvError::Closed) => break,
                    }
                }
                if needs_recheck {
                    verify_download_authority(&ingress, store, &actor, &token, &scope).await?;
                    last_verified = tokio::time::Instant::now();
                }
                first_chunk = false;
                permit.send(Ok(axum::body::Bytes::copy_from_slice(&buf[..n])));
            }

            anyhow::ensure!(
                total == blob.size && format!("{:x}", hasher.finalize()) == blob.expected_sha256,
                "workspace.file_corrupt"
            );
            Ok(())
        }
        .await;
        if result.is_err() {
            let _ = sender
                .send(Err(std::io::Error::other(
                    "workspace.download_revoked_or_unavailable",
                )))
                .await;
        }
    });
    (
        [
            ("content-type", "application/octet-stream".to_owned()),
            ("content-disposition", "attachment".to_owned()),
            ("content-length", content_length),
        ],
        axum::body::Body::from_stream(tokio_stream::wrappers::ReceiverStream::new(receiver)),
    )
        .into_response()
}
async fn artifact_content(
    State(ingress): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Extension(token): Extension<crate::team_auth::TeamTokenHash>,
    Path(id): Path<String>,
) -> Response {
    let result = async { service(&ingress)?.open_artifact_stream(&actor, &id).await }.await;
    match result {
        Ok(blob) => attachment(ingress, actor, token, DownloadScope::Artifact(id), blob),
        Err(e) => error(e),
    }
}
async fn project_content(
    State(ingress): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Extension(token): Extension<crate::team_auth::TeamTokenHash>,
    Path((project, document, version)): Path<(uuid::Uuid, String, u64)>,
) -> Response {
    let result = async {
        service(&ingress)?
            .open_project_document_stream(
                &actor,
                &zen_agent_domain::ProjectId(project),
                &document,
                version,
            )
            .await
    }
    .await;
    match result {
        Ok(blob) => attachment(
            ingress,
            actor,
            token,
            DownloadScope::Project(zen_agent_domain::ProjectId(project), document, version),
            blob,
        ),
        Err(e) => error(e),
    }
}
fn error(error: anyhow::Error) -> Response {
    let code = error.to_string();
    if code == "session.container_capacity" {
        let mut response = zen_agent_http::team::TeamApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "session.container_capacity",
            "container pool is full",
            true,
        )
        .into_response();
        response
            .headers_mut()
            .insert("retry-after", "5".parse().unwrap());
        return response;
    }
    let status = match code.as_str() {
        "workspace.not_found" => StatusCode::NOT_FOUND,
        "workspace.version_conflict"
        | "session.inputs_already_frozen"
        | "session.workspace_cleaned" => StatusCode::CONFLICT,
        "workspace.file_too_large" | "workspace.quota_exceeded" => StatusCode::PAYLOAD_TOO_LARGE,
        "workspace.invalid_logical_path"
        | "workspace.version_invalid"
        | "workspace.content_length_mismatch"
        | "session.too_many_inputs"
        | "session.invalid_input_path"
        | "session.duplicate_input_target" => StatusCode::BAD_REQUEST,
        _ => StatusCode::SERVICE_UNAVAILABLE,
    };
    let code = if status == StatusCode::SERVICE_UNAVAILABLE {
        "workspace.unavailable"
    } else {
        &code
    };
    zen_agent_http::team::TeamApiError::from_code(status, code.to_owned()).into_response()
}
fn service(ingress: &TeamIngress) -> anyhow::Result<&zen_agent_app::workspace::WorkspaceService> {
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
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VersionsQuery {
    cursor: Option<u64>,
    limit: Option<u16>,
}
async fn versions(
    State(ingress): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Path((id, file)): Path<(String, String)>,
    Query(query): Query<VersionsQuery>,
) -> Response {
    let result = async {
        service(&ingress)?
            .file_versions(
                &actor,
                &WorkspaceId(id),
                &file,
                query.cursor,
                usize::from(query.limit.unwrap_or(50)),
            )
            .await
    }
    .await;
    match result {
        Ok(page) => Json(page).into_response(),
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
    Extension(token): Extension<crate::team_auth::TeamTokenHash>,
    Path((id, file, version)): Path<(String, String, u64)>,
) -> Response {
    let result = async {
        service(&ingress)?
            .open_file_version_stream(&actor, &WorkspaceId(id.clone()), &file, version)
            .await
    }
    .await;
    match result {
        Ok(blob) => attachment(
            ingress,
            actor,
            token,
            DownloadScope::Workspace(WorkspaceId(id)),
            blob,
        ),
        Err(e) => error(e),
    }
}
