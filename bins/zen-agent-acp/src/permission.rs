use std::time::Duration;

use agent_client_protocol::schema::v1::{
    PermissionOption, PermissionOptionKind, RequestPermissionOutcome, RequestPermissionRequest,
    RequestPermissionResponse, ToolCallStatus, ToolCallUpdate, ToolCallUpdateFields,
};
use async_trait::async_trait;
use time::{format_description::well_known::Rfc3339, OffsetDateTime};
use tokio::time::Instant;

use crate::error::{BridgeError, BridgeErrorKind};
use zen_agent_client::ApprovalScopeSnapshot;

pub const ALLOW_ONCE_OPTION_ID: &str = "allow_once";
pub const ALLOW_SESSION_OPTION_ID: &str = "allow_session_configuration";
pub const REJECT_ONCE_OPTION_ID: &str = "reject_once";
pub const PERMISSION_HARD_MAX: Duration = Duration::from_secs(30 * 60);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionIdentity {
    pub acp_session_id: String,
    pub zen_session_id: String,
    pub turn_id: String,
    pub tool_call_id: String,
    pub approval_request_id: String,
    pub decision_request_id: String,
    pub cleanup_request_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionDecision {
    ApproveOnce,
    ApproveSession,
    RejectOnce,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalResolution {
    Approved,
    Denied,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionLifecycle {
    Registered,
    RequestWritten,
    ResponseSelected,
    DecisionSubmitted,
    ResolutionConfirmed,
    CleanupClaimed,
    DeniedConfirmed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingPermissionSnapshot {
    pub identity: PermissionIdentity,
    pub deadline: Instant,
    pub resume_state: crate::turn::TurnState,
    pub lifecycle: PermissionLifecycle,
    pub selected: Option<PermissionDecision>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionSelection {
    Won,
    Duplicate,
    Conflict,
}

pub fn validate_acp_effective_scope(scope: ApprovalScopeSnapshot) -> Result<(), BridgeError> {
    if scope == ApprovalScopeSnapshot::Once {
        Ok(())
    } else {
        Err(BridgeError::new(
            BridgeErrorKind::Internal,
            "acp.permission.scope_not_once",
        ))
    }
}

#[async_trait]
pub trait AcpPermissionPort: Send + Sync {
    async fn send_permission_request(
        &self,
        request: RequestPermissionRequest,
    ) -> Result<PermissionResponseWaiter, BridgeError>;
}

pub struct PermissionResponseWaiter {
    response: std::pin::Pin<
        Box<
            dyn std::future::Future<Output = Result<RequestPermissionResponse, BridgeError>> + Send,
        >,
    >,
}

impl PermissionResponseWaiter {
    pub fn new(
        response: impl std::future::Future<Output = Result<RequestPermissionResponse, BridgeError>>
            + Send
            + 'static,
    ) -> Self {
        Self {
            response: Box::pin(response),
        }
    }

    pub fn ready(response: Result<RequestPermissionResponse, BridgeError>) -> Self {
        Self::new(async move { response })
    }

    pub async fn wait(self, deadline: Instant) -> Result<RequestPermissionResponse, BridgeError> {
        tokio::time::timeout_at(deadline, self.response)
            .await
            .map_err(|_| {
                BridgeError::new(BridgeErrorKind::SessionConflict, "acp.permission.timeout")
            })?
    }
}

pub fn build_permission_request(
    identity: &PermissionIdentity,
) -> Result<RequestPermissionRequest, BridgeError> {
    build_permission_request_with_session(identity, false)
}

pub fn build_permission_request_with_session(
    identity: &PermissionIdentity,
    session_allowed: bool,
) -> Result<RequestPermissionRequest, BridgeError> {
    if [
        identity.acp_session_id.as_str(),
        identity.zen_session_id.as_str(),
        identity.turn_id.as_str(),
        identity.tool_call_id.as_str(),
        identity.approval_request_id.as_str(),
        identity.decision_request_id.as_str(),
        identity.cleanup_request_id.as_str(),
    ]
    .iter()
    .any(|value| value.is_empty())
    {
        return Err(BridgeError::new(
            BridgeErrorKind::Internal,
            "acp.permission.identity_invalid",
        ));
    }

    let mut request = RequestPermissionRequest::new(
        identity.acp_session_id.clone(),
        ToolCallUpdate::new(
            identity.tool_call_id.clone(),
            ToolCallUpdateFields::new().status(ToolCallStatus::Pending),
        ),
        vec![
            PermissionOption::new(
                ALLOW_ONCE_OPTION_ID,
                "Allow once",
                PermissionOptionKind::AllowOnce,
            ),
            PermissionOption::new(
                REJECT_ONCE_OPTION_ID,
                "Reject once",
                PermissionOptionKind::RejectOnce,
            ),
        ],
    );
    if session_allowed {
        // The user approves this grant creation once. The service owns its
        // bounded Session lifetime; the ACP client must not remember it forever.
        request.options.insert(0, PermissionOption::new(
            ALLOW_SESSION_OPTION_ID,
            "Allow for this Session and fixed configuration",
            PermissionOptionKind::AllowOnce,
        ));
    }
    Ok(request)
}

pub fn decode_permission_response(
    response: RequestPermissionResponse,
) -> Result<PermissionDecision, BridgeError> {
    decode_permission_response_with_session(response, false)
}

pub fn decode_permission_response_with_session(
    response: RequestPermissionResponse,
    session_allowed: bool,
) -> Result<PermissionDecision, BridgeError> {
    match response.outcome {
        RequestPermissionOutcome::Selected(selected)
            if session_allowed && selected.option_id.0.as_ref() == ALLOW_SESSION_OPTION_ID =>
        {
            Ok(PermissionDecision::ApproveSession)
        }
        RequestPermissionOutcome::Selected(selected)
            if selected.option_id.0.as_ref() == ALLOW_ONCE_OPTION_ID =>
        {
            Ok(PermissionDecision::ApproveOnce)
        }
        RequestPermissionOutcome::Selected(selected)
            if selected.option_id.0.as_ref() == REJECT_ONCE_OPTION_ID =>
        {
            Ok(PermissionDecision::RejectOnce)
        }
        RequestPermissionOutcome::Selected(_) => Err(BridgeError::new(
            BridgeErrorKind::UnsupportedContent,
            "acp.permission.option_invalid",
        )),
        RequestPermissionOutcome::Cancelled => Err(BridgeError::new(
            BridgeErrorKind::SessionConflict,
            "acp.permission.cancelled",
        )),
        _ => Err(BridgeError::new(
            BridgeErrorKind::UnsupportedContent,
            "acp.permission.outcome_invalid",
        )),
    }
}

pub fn effective_permission_deadline(
    now: Instant,
    now_utc: OffsetDateTime,
    expires_at: Option<&str>,
    turn_deadline: Instant,
    configured_timeout: Duration,
) -> Result<Instant, BridgeError> {
    let mut deadline = now + configured_timeout.min(PERMISSION_HARD_MAX);
    deadline = deadline.min(turn_deadline);
    if let Some(raw) = expires_at {
        let expiry = OffsetDateTime::parse(raw, &Rfc3339).map_err(|_| {
            BridgeError::new(
                BridgeErrorKind::UnsupportedContent,
                "acp.permission.expiry_invalid",
            )
        })?;
        let remaining: Duration = (expiry - now_utc).try_into().map_err(|_| {
            BridgeError::new(BridgeErrorKind::SessionConflict, "acp.permission.expired")
        })?;
        if remaining.is_zero() {
            return Err(BridgeError::new(
                BridgeErrorKind::SessionConflict,
                "acp.permission.expired",
            ));
        }
        deadline = deadline.min(now + remaining);
    }
    Ok(deadline)
}
