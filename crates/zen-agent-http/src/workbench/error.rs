use axum::{
    extract::{FromRequest, Request},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use futures::StreamExt;
use serde::de::DeserializeOwned;
use serde_json::json;
use zen_agent_domain::mobile_access::parse_json_strict;

pub const WORKBENCH_ERROR_SCHEMA_VERSION: &str = "zen.workbench.error/v1";
pub const WORKBENCH_JSON_BODY_LIMIT: usize = 256 * 1024;

#[derive(Debug)]
pub struct WorkbenchApiError {
    status: StatusCode,
    code: &'static str,
    message: String,
    retryable: bool,
}

impl WorkbenchApiError {
    pub fn new(
        status: StatusCode,
        code: &'static str,
        message: impl Into<String>,
        retryable: bool,
    ) -> Self {
        Self {
            status,
            code,
            message: message.into(),
            retryable,
        }
    }

    pub fn invalid_input() -> Self {
        Self::new(
            StatusCode::BAD_REQUEST,
            "workbench.invalid_input",
            "invalid request input",
            false,
        )
    }

    pub fn query_token_forbidden() -> Self {
        Self::new(
            StatusCode::BAD_REQUEST,
            "workbench.query_token_forbidden",
            "tokens are forbidden in URL query parameters",
            false,
        )
    }

    pub fn body_too_large() -> Self {
        Self::new(
            StatusCode::BAD_REQUEST,
            "workbench.body_too_large",
            "request body exceeds the 256 KiB workbench limit",
            false,
        )
    }

    pub fn unauthenticated() -> Self {
        Self::new(
            StatusCode::UNAUTHORIZED,
            "workbench.unauthenticated",
            "missing or invalid workbench bearer token",
            false,
        )
    }

    pub fn non_loopback_peer() -> Self {
        Self::new(
            StatusCode::FORBIDDEN,
            "workbench.non_loopback_peer",
            "local workbench only accepts loopback listeners and peers",
            false,
        )
    }

    pub fn host_denied() -> Self {
        Self::new(
            StatusCode::FORBIDDEN,
            "workbench.host_denied",
            "request host is not the bound workbench loopback authority",
            false,
        )
    }

    pub fn origin_denied() -> Self {
        Self::new(
            StatusCode::FORBIDDEN,
            "workbench.origin_denied",
            "request origin is not in local_workbench.allowed_origins",
            false,
        )
    }

    pub fn forbidden(message: impl Into<String>) -> Self {
        Self::new(
            StatusCode::FORBIDDEN,
            "workbench.forbidden",
            message,
            false,
        )
    }

    pub fn not_found() -> Self {
        Self::new(
            StatusCode::NOT_FOUND,
            "workbench.not_found",
            "workbench resource not found",
            false,
        )
    }

    pub fn conflict(message: impl Into<String>) -> Self {
        Self::new(
            StatusCode::CONFLICT,
            "workbench.conflict",
            message,
            false,
        )
    }

    pub fn session_busy() -> Self {
        Self::new(
            StatusCode::CONFLICT,
            "workbench.session_busy",
            "session already has an active turn",
            true,
        )
    }

    pub fn sse_capacity_exceeded() -> Self {
        Self::new(
            StatusCode::TOO_MANY_REQUESTS,
            "workbench.sse_capacity_exceeded",
            "maximum concurrent workbench SSE connections reached",
            true,
        )
    }

    pub fn unavailable() -> Self {
        Self::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "workbench.unavailable",
            "local workbench is unavailable",
            true,
        )
    }
}

impl IntoResponse for WorkbenchApiError {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(json!({
                "schema_version": WORKBENCH_ERROR_SCHEMA_VERSION,
                "error": self.code,
                "message": self.message,
                "retryable": self.retryable,
            })),
        )
            .into_response()
    }
}

pub async fn not_found() -> WorkbenchApiError {
    WorkbenchApiError::not_found()
}

pub async fn method_not_allowed() -> WorkbenchApiError {
    WorkbenchApiError::new(
        StatusCode::METHOD_NOT_ALLOWED,
        "workbench.method_not_allowed",
        "HTTP method is not allowed for this workbench route",
        false,
    )
}

pub struct WorkbenchJson<T>(pub T);

pub struct WorkbenchOptionalJson<T>(pub Option<T>);

async fn read_json_bytes(request: Request, require_json_content_type: bool) -> Result<Vec<u8>, WorkbenchApiError> {
    let content_types = request
        .headers()
        .get_all(header::CONTENT_TYPE)
        .iter()
        .collect::<Vec<_>>();
    if content_types.len() > 1 {
        return Err(WorkbenchApiError::invalid_input());
    }
    let is_json = content_types
        .first()
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| {
            value
                .split(';')
                .next()
                .is_some_and(|media| media.trim().eq_ignore_ascii_case("application/json"))
        });
    if require_json_content_type && !is_json {
        return Err(WorkbenchApiError::invalid_input());
    }
    if request
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok())
        .is_some_and(|length| length > WORKBENCH_JSON_BODY_LIMIT as u64)
    {
        return Err(WorkbenchApiError::body_too_large());
    }
    let mut bytes = Vec::new();
    let mut stream = request.into_body().into_data_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| WorkbenchApiError::invalid_input())?;
        if bytes.len() + chunk.len() > WORKBENCH_JSON_BODY_LIMIT {
            return Err(WorkbenchApiError::body_too_large());
        }
        bytes.extend_from_slice(&chunk);
    }
    if !require_json_content_type && !bytes.is_empty() && !is_json {
        return Err(WorkbenchApiError::invalid_input());
    }
    Ok(bytes)
}

fn parse_json_body<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, WorkbenchApiError> {
    let raw = std::str::from_utf8(bytes).map_err(|_| WorkbenchApiError::invalid_input())?;
    let value = parse_json_strict(raw).map_err(|_| WorkbenchApiError::invalid_input())?;
    serde_json::from_value(value).map_err(|_| WorkbenchApiError::invalid_input())
}

#[axum::async_trait]
impl<T, S> FromRequest<S> for WorkbenchJson<T>
where
    T: DeserializeOwned + Send,
    S: Send + Sync,
{
    type Rejection = WorkbenchApiError;

    async fn from_request(request: Request, _state: &S) -> Result<Self, Self::Rejection> {
        let bytes = read_json_bytes(request, true).await?;
        parse_json_body(&bytes).map(WorkbenchJson)
    }
}

#[axum::async_trait]
impl<T, S> FromRequest<S> for WorkbenchOptionalJson<T>
where
    T: DeserializeOwned + Send,
    S: Send + Sync,
{
    type Rejection = WorkbenchApiError;

    async fn from_request(request: Request, _state: &S) -> Result<Self, Self::Rejection> {
        let bytes = read_json_bytes(request, false).await?;
        if bytes.is_empty() {
            return Ok(Self(None));
        }
        parse_json_body(&bytes).map(|value| Self(Some(value)))
    }
}
