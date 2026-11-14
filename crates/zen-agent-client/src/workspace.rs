//! Minimal authenticated workspace transfers shared by command-line clients.
use crate::{auth::TeamAuthClient, ClientError};
use reqwest::Method;
use serde_json::Value;
use std::path::Path;
use zen_agent_adapters::{KeyringProtectedSecretBackend, ProtectedSecretBackend};

const MAX_BYTES: u64 = 100 * 1024 * 1024;
fn failure(code: &str) -> ClientError {
    ClientError::RpcFailed {
        code: code.into(),
        message: code.into(),
    }
}

pub struct WorkspaceClient<B = KeyringProtectedSecretBackend> {
    endpoint: url::Url,
    auth: TeamAuthClient<B>,
    client: reqwest::Client,
}
impl WorkspaceClient {
    pub fn new(endpoint: impl Into<String>) -> Result<Self, ClientError> {
        Self::with_backend(endpoint, KeyringProtectedSecretBackend)
    }
}
impl<B: ProtectedSecretBackend> WorkspaceClient<B> {
    pub fn with_backend(endpoint: impl Into<String>, backend: B) -> Result<Self, ClientError> {
        let endpoint = endpoint.into();
        let auth = TeamAuthClient::with_backend(endpoint.clone(), backend)?;
        let endpoint = url::Url::parse(&endpoint).map_err(|_| failure("INVALID_ARGUMENT"))?;
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(120))
            .build()
            .map_err(|_| failure("UNAVAILABLE"))?;
        Ok(Self {
            endpoint,
            auth,
            client,
        })
    }
    async fn request(
        &self,
        method: Method,
        segments: &[&str],
    ) -> Result<reqwest::RequestBuilder, ClientError> {
        let mut url = self.endpoint.clone();
        url.path_segments_mut()
            .map_err(|_| failure("INVALID_ARGUMENT"))?
            .clear()
            .extend(segments);
        let mut bearer =
            http::HeaderValue::from_str(&format!("Bearer {}", self.auth.http_token().await?))
                .map_err(|_| failure("UNAUTHENTICATED"))?;
        bearer.set_sensitive(true);
        Ok(self
            .client
            .request(method, url)
            .header(http::header::AUTHORIZATION, bearer))
    }
    async fn success(response: reqwest::Response) -> Result<reqwest::Response, ClientError> {
        if response.status().is_success() {
            return Ok(response);
        }
        let code = match response.status().as_u16() {
            400 => "INVALID_ARGUMENT",
            401 => "UNAUTHENTICATED",
            403 => "PERMISSION_DENIED",
            404 => "NOT_FOUND",
            409 => "workspace.version_conflict",
            413 => "workspace.quota_exceeded",
            _ => "UNAVAILABLE",
        };
        Err(failure(code))
    }
    async fn json(response: reqwest::Response) -> Result<Value, ClientError> {
        let mut response = Self::success(response).await?;
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| failure("UNAVAILABLE"))? {
            if bytes.len() + chunk.len() > 1024 * 1024 {
                return Err(failure("RESOURCE_EXHAUSTED"));
            }
            bytes.extend_from_slice(&chunk);
        }
        serde_json::from_slice(&bytes).map_err(|_| failure("DATA_LOSS"))
    }
    pub async fn list(&self, workspace: &str) -> Result<Value, ClientError> {
        Self::json(
            self.request(
                Method::GET,
                &["api", "v1", "workspaces", workspace, "files"],
            )
            .await?
            .send()
            .await
            .map_err(|_| failure("UNAVAILABLE"))?,
        )
        .await
    }

    async fn repository_json(response: reqwest::Response) -> Result<Value, ClientError> {
        if response.status() == reqwest::StatusCode::CONFLICT {
            return Err(failure("repository.binding_conflict"));
        }
        Self::json(response).await
    }
    pub async fn repository(&self, workspace: &str) -> Result<Value, ClientError> {
        Self::repository_json(
            self.request(
                Method::GET,
                &["api", "v1", "workspaces", workspace, "repository"],
            )
            .await?
            .send()
            .await
            .map_err(|_| failure("UNAVAILABLE"))?,
        )
        .await
    }
    pub async fn bind_repository(
        &self,
        workspace: &str,
        input: Value,
    ) -> Result<Value, ClientError> {
        if input.to_string().len() > 8192 {
            return Err(failure("INVALID_ARGUMENT"));
        }
        Self::repository_json(
            self.request(
                Method::PUT,
                &["api", "v1", "workspaces", workspace, "repository"],
            )
            .await?
            .json(&input)
            .send()
            .await
            .map_err(|_| failure("UNAVAILABLE"))?,
        )
        .await
    }
    pub async fn unbind_repository(
        &self,
        workspace: &str,
        expected_version: u64,
    ) -> Result<Value, ClientError> {
        Self::repository_json(
            self.request(
                Method::DELETE,
                &["api", "v1", "workspaces", workspace, "repository"],
            )
            .await?
            .query(&[("expected_version", expected_version)])
            .send()
            .await
            .map_err(|_| failure("UNAVAILABLE"))?,
        )
        .await
    }
    pub async fn upload(
        &self,
        workspace: &str,
        path: &Path,
        logical: &str,
        expected: Option<u64>,
    ) -> Result<Value, ClientError> {
        use tokio::io::AsyncReadExt;
        let file = tokio::fs::File::open(path)
            .await
            .map_err(|_| failure("workspace.local_file_unavailable"))?;
        let meta = file
            .metadata()
            .await
            .map_err(|_| failure("workspace.local_file_unavailable"))?;
        if !meta.is_file() || meta.len() > MAX_BYTES {
            return Err(failure("workspace.file_too_large"));
        }
        let mut request = self
            .request(
                Method::POST,
                &["api", "v1", "workspaces", workspace, "files"],
            )
            .await?
            .query(&[("logical_path", logical)]);
        if let Some(version) = expected {
            request = request.query(&[("expected_version", version)]);
        }
        let body =
            reqwest::Body::wrap_stream(tokio_util::io::ReaderStream::new(file.take(MAX_BYTES + 1)));
        Self::json(
            request
                .header("content-length", meta.len())
                .body(body)
                .send()
                .await
                .map_err(|_| failure("UNAVAILABLE"))?,
        )
        .await
    }
    /// `inputs` only contains fixed source IDs/versions and relative destination paths.
    pub async fn create_session(
        &self,
        workspace: &str,
        inputs: Value,
    ) -> Result<Value, ClientError> {
        Self::json(
            self.request(
                Method::POST,
                &["api", "v1", "workspaces", workspace, "sessions"],
            )
            .await?
            .json(&serde_json::json!({"inputs":inputs}))
            .send()
            .await
            .map_err(|_| failure("UNAVAILABLE"))?,
        )
        .await
    }
    pub async fn download_file(
        &self,
        workspace: &str,
        file: &str,
        version: u64,
        destination: &Path,
    ) -> Result<(), ClientError> {
        self.download(
            &[
                "api",
                "v1",
                "workspaces",
                workspace,
                "files",
                file,
                "versions",
                &version.to_string(),
                "content",
            ],
            destination,
        )
        .await
    }
    pub async fn download_artifact(
        &self,
        artifact: &str,
        destination: &Path,
    ) -> Result<(), ClientError> {
        self.download(
            &["api", "v1", "artifacts", artifact, "content"],
            destination,
        )
        .await
    }
    async fn download(&self, segments: &[&str], destination: &Path) -> Result<(), ClientError> {
        let response = Self::success(
            self.request(Method::GET, segments)
                .await?
                .send()
                .await
                .map_err(|_| failure("UNAVAILABLE"))?,
        )
        .await?;
        Self::write_download(response, destination).await
    }
    pub async fn team_quotas(&self, kind: &str, id: &str) -> Result<Value, ClientError> {
        self.team_quota_request(kind, id, None).await
    }
    pub async fn set_team_user_enabled(&self, id: &str, enabled: bool) -> Result<Value, ClientError> {
        let response = self.request(Method::PATCH, &["api","v1","team","users",id]).await?
            .json(&serde_json::json!({"enabled":enabled})).send().await.map_err(|_| failure("UNAVAILABLE"))?;
        Self::json(response).await
    }
    pub async fn set_team_project_member(&self, project: &str, user: &str, role: Option<&str>) -> Result<Value, ClientError> {
        if role.is_some_and(|r| !matches!(r,"maintainer"|"developer")) {
            return Err(failure("INVALID_ARGUMENT"));
        }
        let request = self.request(if role.is_some() { Method::PUT } else { Method::DELETE },
            &["api","v1","team","projects",project,"members",user]).await?;
        let request = if let Some(role) = role { request.json(&serde_json::json!({"role":role})) } else { request };
        Self::json(request.send().await.map_err(|_| failure("UNAVAILABLE"))?).await
    }
    pub async fn set_team_quotas(&self, kind: &str, id: &str, patch: &Value) -> Result<Value, ClientError> {
        self.team_quota_request(kind, id, Some(patch)).await
    }
    async fn team_quota_request(&self, kind: &str, id: &str, patch: Option<&Value>) -> Result<Value, ClientError> {
        if !matches!(kind, "users" | "projects") || id.is_empty() {
            return Err(failure("INVALID_ARGUMENT"));
        }
        let request = self.request(if patch.is_some() { Method::PATCH } else { Method::GET },
            &["api", "v1", "team", kind, id, "quotas"]).await?;
        let request = if let Some(patch) = patch { request.json(patch) } else { request };
        Self::json(request.send().await.map_err(|_| failure("UNAVAILABLE"))?).await
    }

    /// Reuses the shared login, no-redirect policy, streaming size bound and
    /// create-new destination behavior of workspace downloads.
    pub async fn export_team_audit(
        &self,
        format: &str,
        query: &[(&str, &str)],
        destination: &Path,
    ) -> Result<(), ClientError> {
        if !matches!(format, "csv" | "jsonl") {
            return Err(failure("INVALID_ARGUMENT"));
        }
        if query
            .iter()
            .any(|(key, _)| !matches!(*key, "from" | "to" | "project_id" | "session_id"))
        {
            return Err(failure("INVALID_ARGUMENT"));
        }
        let response = Self::success(
            self.request(Method::GET, &["api", "v1", "team", "audit", "export"])
                .await?
                .query(&query)
                .query(&[("format", format)])
                .send()
                .await
                .map_err(|_| failure("UNAVAILABLE"))?,
        )
        .await?;
        Self::write_download(response, destination).await
    }
    async fn write_download(
        mut response: reqwest::Response,
        destination: &Path,
    ) -> Result<(), ClientError> {
        use tokio::io::AsyncWriteExt;
        if response.content_length().is_some_and(|s| s > MAX_BYTES) {
            return Err(failure("workspace.file_too_large"));
        }
        let mut file = tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(destination)
            .await
            .map_err(|_| failure("workspace.destination_exists_or_unavailable"))?;
        let result = async {
            let mut size = 0u64;
            while let Some(chunk) = response.chunk().await.map_err(|_| failure("UNAVAILABLE"))? {
                size += chunk.len() as u64;
                if size > MAX_BYTES {
                    return Err(failure("workspace.file_too_large"));
                }
                file.write_all(&chunk)
                    .await
                    .map_err(|_| failure("workspace.local_write_failed"))?;
            }
            file.flush()
                .await
                .map_err(|_| failure("workspace.local_write_failed"))
        }
        .await;
        drop(file);
        // Keep an incomplete new file on failure. Never unlink a pathname that
        // another local process may have replaced while this download ran.
        result
    }
}
