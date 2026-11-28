//! Repository settings share the existing authenticated team router.
use crate::team_auth::TeamIngress;
use anyhow::Result;
use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
    Extension, Json, Router,
};
use clap::Subcommand;
use serde::Deserialize;
use std::sync::Arc;
use zen_agent_domain::{ActorContext, ProjectId, RepositoryBindingInput, UserId, WorkspaceId};

#[derive(Debug, Subcommand)]
pub enum RepositoryCredentialCommand {
    /// Read a token from stdin. Never pass it as a command argument.
    Put {
        #[arg(long)]
        owner_id: uuid::Uuid,
        #[arg(long)]
        credential_id: String,
        #[arg(long)]
        project_id: Option<uuid::Uuid>,
    },
    Revoke {
        #[arg(long)]
        credential_id: String,
    },
}
pub async fn run_credential(
    database_url: &str,
    profile_dir: Option<&std::path::Path>,
    command: RepositoryCredentialCommand,
) -> Result<()> {
    let store = Arc::new(zen_agent_adapters::SqliteRuntimeStateStore::connect(database_url).await?);
    let service = zen_agent_app::repository::RepositoryService::new(
        store,
        Arc::new(zen_agent_adapters::RepositorySecrets::new(
            crate::secret_backend::build_for_database_url(database_url, profile_dir)?,
        )),
        vec![],
    )?;
    let metadata = match command {
        RepositoryCredentialCommand::Put {
            owner_id,
            credential_id,
            project_id,
        } => {
            use std::io::Read;
            let mut token = String::new();
            std::io::stdin()
                .take(16 * 1024 + 3)
                .read_to_string(&mut token)?;
            anyhow::ensure!(
                token.len() <= 16 * 1024 + 2,
                "repository.invalid_credential"
            );
            let token = token.trim_end_matches(['\r', '\n']);
            service
                .put_credential(
                    &UserId(owner_id),
                    project_id.map(ProjectId).as_ref(),
                    &credential_id,
                    token,
                )
                .await?
        }
        RepositoryCredentialCommand::Revoke { credential_id } => {
            service.revoke_credential(&credential_id).await?
        }
    };
    println!(
        "{}",
        serde_json::json!({"credential_id": metadata.credential_id, "credential_version": metadata.credential_version, "revoked": metadata.revoked})
    );
    Ok(())
}
pub(crate) fn origins_from_env() -> Result<Vec<zen_agent_domain::RepositoryOrigin>> {
    match std::env::var("ZEN_AGENT_REPOSITORY_ORIGINS") {
        Ok(raw) => {
            anyhow::ensure!(raw.len() <= 8192, "repository.invalid_origin_policy");
            Ok(serde_json::from_str(&raw)?)
        }
        Err(std::env::VarError::NotPresent) => Ok(vec![]),
        Err(_) => anyhow::bail!("repository.invalid_origin_policy"),
    }
}
pub(crate) fn router() -> Router<TeamIngress> {
    Router::new().route(
        "/api/v1/workspaces/:id/repository",
        get(read).put(bind).delete(unbind),
    )
}
fn service(ingress: &TeamIngress) -> Result<&zen_agent_app::repository::RepositoryService> {
    ingress
        .workspace_files
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("repository.not_configured"))?
        .repositories()
}
fn response(result: Result<serde_json::Value>) -> Response {
    match result {
        Ok(value) => Json(value).into_response(),
        Err(error) => {
            let code = error.to_string();
            let status = match code.as_str() {
                "workspace.not_found" => StatusCode::NOT_FOUND,
                "repository.binding_conflict" => StatusCode::CONFLICT,
                "repository.credential_unavailable" => StatusCode::FORBIDDEN,
                "repository.invalid_remote"
                | "repository.invalid_ref"
                | "repository.remote_not_allowed"
                | "repository.private_remote_denied" => StatusCode::BAD_REQUEST,
                _ => StatusCode::SERVICE_UNAVAILABLE,
            };
            let code = if status == StatusCode::SERVICE_UNAVAILABLE {
                "repository.unavailable"
            } else {
                &code
            };
            zen_agent_http::team::TeamApiError::from_code(status, code.to_owned()).into_response()
        }
    }
}
async fn read(
    State(ingress): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Path(id): Path<String>,
) -> Response {
    response(
        async {
            let binding = service(&ingress)?
                .get_repository(&actor, &WorkspaceId(id))
                .await?;
            // Web/CLI GET needs status only; never expose credential identifiers.
            Ok(binding
                .map(|b| {
                    serde_json::json!({
                        "remote_url": b.remote_url, "default_ref": b.default_ref,
                        "binding_version": b.binding_version, "publish_enabled": b.publish_enabled,
                    })
                })
                .unwrap_or(serde_json::Value::Null))
        }
        .await,
    )
}
async fn bind(
    State(ingress): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Path(id): Path<String>,
    Json(input): Json<RepositoryBindingInput>,
) -> Response {
    response(
        async {
            Ok(serde_json::to_value(
                service(&ingress)?
                    .bind_repository(&actor, &WorkspaceId(id), &input)
                    .await?,
            )?)
        }
        .await,
    )
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Unbind {
    expected_version: u64,
}
async fn unbind(
    State(ingress): State<TeamIngress>,
    Extension(actor): Extension<ActorContext>,
    Path(id): Path<String>,
    Query(input): Query<Unbind>,
) -> Response {
    response(
        async {
            service(&ingress)?
                .unbind_repository(&actor, &WorkspaceId(id), input.expected_version)
                .await?;
            Ok(serde_json::json!({"unbound":true,"binding_version":input.expected_version+1}))
        }
        .await,
    )
}
