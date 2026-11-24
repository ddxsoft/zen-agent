//! Team HTTP contract primitives for `zen-team` (Web + future team mobile clients).

use axum::{
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Serialize;

pub use crate::shared::validate_request_headers;

/// Cookie storing the short-lived Feishu login challenge nonce.
pub const TEAM_LOGIN_COOKIE: &str = "__Host-zen-login";
/// Cookie storing the authenticated Team Web `HttpOnly` session token.
pub const TEAM_SESSION_COOKIE: &str = "zen_team_session";
/// Custom CSRF request header required for cookie-authenticated mutations.
pub const TEAM_WEB_CSRF_HEADER: &str = "x-zen-requested-with";

/// Standardized JSON error envelope for Team HTTP endpoints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TeamApiError {
    #[serde(skip_serializing)]
    pub status: StatusCode,
    pub error: &'static str,
    pub message: String,
    pub retryable: bool,
}

impl TeamApiError {
    pub fn new(
        status: StatusCode,
        error: &'static str,
        message: impl Into<String>,
        retryable: bool,
    ) -> Self {
        Self {
            status,
            error,
            message: message.into(),
            retryable,
        }
    }
}

impl IntoResponse for TeamApiError {
    fn into_response(self) -> Response {
        let mut response = (self.status, Json(&self)).into_response();
        response
            .headers_mut()
            .insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
        response
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;

    #[tokio::test]
    async fn team_api_error_emits_no_store_json_contract() {
        let response = TeamApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "session.container_capacity",
            "container pool is full",
            true,
        )
        .into_response();
        assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(
            response.headers().get(header::CACHE_CONTROL).unwrap(),
            "no-store"
        );
        let body = to_bytes(response.into_body(), 1024).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["error"], "session.container_capacity");
        assert_eq!(json["message"], "container pool is full");
        assert_eq!(json["retryable"], true);
    }
}
