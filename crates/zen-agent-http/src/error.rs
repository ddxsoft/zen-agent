use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde_json::json;
use zen_agent_domain::mobile_access::AccessError;
pub(crate) struct ApiError {
    pub error: AccessError,
    pub request_id: Option<String>,
}
impl ApiError {
    pub fn new(error: AccessError) -> Self {
        Self {
            error,
            request_id: None,
        }
    }
    pub fn with_request(mut self, id: &str) -> Self {
        if !id.is_empty() && id.chars().count() <= 128 {
            self.request_id = Some(id.into())
        }
        self
    }
}
impl From<AccessError> for ApiError {
    fn from(e: AccessError) -> Self {
        Self::new(e)
    }
}
impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let message = match self.error.status {
            401 => "Authentication required",
            403 => "Request not permitted",
            404 => "Resource not found",
            409 => "Request conflicts with existing state",
            410 => "Result expired",
            413 => "Request or result exceeds its budget",
            422 => "Request rejected",
            429 => "Instance capacity is full",
            502 => "Upstream result rejected",
            503 => "Service unavailable",
            504 => "Execution deadline exceeded",
            _ => "Request failed",
        };
        (StatusCode::from_u16(self.error.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),Json(json!({"schema_version":"mobile-api-v1","error":{"code":self.error.code,"message":message,"request_id":self.request_id,"retryable":self.error.retryable}}))).into_response()
    }
}
pub(crate) async fn not_found() -> ApiError {
    AccessError::not_found().into()
}
