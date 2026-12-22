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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalDisplayContext {
    pub title: String,
    pub raw_input: serde_json::Value,
}

impl ApprovalDisplayContext {
    pub fn from_payload(payload: &zen_agent_domain::ApprovalRequiredPayload) -> Self {
        const MAX_TITLE_BYTES: usize = 512;
        const MAX_TITLE_COMMAND_BYTES: usize = 256;

        let action = zen_agent_domain::redact_credential_text(&payload.requested_action);
        let base_title = if payload.requested_action == "native.shell.run"
            || payload.requested_action.starts_with("native.shell.run:")
        {
            "Run shell command".to_owned()
        } else if action.is_empty() {
            "Approval required".to_owned()
        } else {
            action
        };
        let command = payload
            .command
            .as_deref()
            .map(zen_agent_domain::redact_credential_text)
            .filter(|value| !value.is_empty());
        let cwd_relative = payload
            .cwd_relative
            .as_deref()
            .map(zen_agent_domain::redact_credential_text)
            .filter(|value| !value.is_empty());
        let classification = payload
            .classification
            .as_deref()
            .map(zen_agent_domain::redact_credential_text)
            .filter(|value| !value.is_empty());
        let execpolicy_family = payload
            .execpolicy_family
            .as_deref()
            .map(zen_agent_domain::redact_credential_text)
            .filter(|value| !value.is_empty());
        let execpolicy_digest = payload
            .execpolicy_digest
            .as_deref()
            .map(zen_agent_domain::redact_credential_text)
            .filter(|value| !value.is_empty());

        let mut tags = String::new();
        if let Some(cwd) = cwd_relative.as_deref() {
            tags.push_str(&format!(" [cwd: {cwd}]"));
        }
        if let Some(timeout) = payload.timeout_secs {
            tags.push_str(&format!(" [timeout: {timeout}s]"));
        }
        if let Some(classification) = classification.as_deref() {
            tags.push_str(&format!(" [classification: {classification}]"));
        }
        if let Some(family) = execpolicy_family.as_deref() {
            tags.push_str(&format!(" [execpolicy: {family}]"));
        }

        let mut title = base_title;
        if let Some(command) = command.as_deref() {
            title.push_str(": ");
            let cmd_budget = MAX_TITLE_BYTES
                .saturating_sub(title.len() + tags.len())
                .min(MAX_TITLE_COMMAND_BYTES);
            if command.len() > cmd_budget {
                let prefix = truncate_approval_text(command, cmd_budget.saturating_sub(3));
                title.push_str(&prefix);
                title.push_str("...");
            } else {
                title.push_str(command);
            }
        }
        title.push_str(&tags);
        let title = truncate_approval_text(
            &zen_agent_domain::redact_credential_text(&title),
            MAX_TITLE_BYTES,
        );

        let mut raw = serde_json::Map::new();
        raw.insert(
            "summary".to_owned(),
            serde_json::Value::String(title.clone()),
        );
        if let Some(command) = command {
            raw.insert("command".to_owned(), serde_json::Value::String(command));
        }
        if let Some(cwd) = cwd_relative {
            raw.insert("cwd_relative".to_owned(), serde_json::Value::String(cwd));
        }
        if let Some(timeout) = payload.timeout_secs {
            raw.insert("timeout_secs".to_owned(), serde_json::json!(timeout));
        }
        if let Some(classification) = classification {
            raw.insert(
                "classification".to_owned(),
                serde_json::Value::String(classification),
            );
        }
        if let Some(family) = execpolicy_family {
            raw.insert(
                "execpolicy_family".to_owned(),
                serde_json::Value::String(family),
            );
        }
        if let Some(digest) = execpolicy_digest {
            raw.insert(
                "execpolicy_digest".to_owned(),
                serde_json::Value::String(digest),
            );
        }
        Self {
            title,
            raw_input: serde_json::Value::Object(raw),
        }
    }
}

fn truncate_approval_text(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

pub fn approval_display_context_from_payload_json(
    payload_json: &str,
) -> Option<ApprovalDisplayContext> {
    let payload: zen_agent_domain::ApprovalRequiredPayload =
        serde_json::from_str(payload_json).ok()?;
    Some(ApprovalDisplayContext::from_payload(&payload))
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
    build_permission_request_with_session_and_context(identity, session_allowed, None)
}

pub fn build_permission_request_with_session_and_context(
    identity: &PermissionIdentity,
    session_allowed: bool,
    display_context: Option<&ApprovalDisplayContext>,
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

    let mut fields = ToolCallUpdateFields::new().status(ToolCallStatus::Pending);
    if let Some(context) = display_context {
        if !context.title.is_empty() {
            fields = fields.title(context.title.clone());
        }
        if !context.raw_input.is_null() {
            fields = fields.raw_input(context.raw_input.clone());
        }
    }
    let mut request = RequestPermissionRequest::new(
        identity.acp_session_id.clone(),
        ToolCallUpdate::new(identity.tool_call_id.clone(), fields),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permission_request_projects_redacted_shell_display_context_without_widening_scope() {
        let payload = zen_agent_domain::ApprovalRequiredPayload {
            approval_request_id: "approval-1".to_owned(),
            task_id: "task-1".to_owned(),
            session_id: "session-1".to_owned(),
            turn_id: "turn-1".to_owned(),
            tool_call_id: "tool-1".to_owned(),
            approval_state: "PENDING".to_owned(),
            expires_at: None,
            requested_action: "native.shell.run".to_owned(),
            reason: "sandbox.opaque_shell".to_owned(),
            command: Some("curl -H 'Authorization: Bearer sk-secret' https://example.test".to_owned()),
            path: None,
            workspace_root: None,
            sandbox_profile_name: "windows_native".to_owned(),
            estimated_tool_units: 0,
            risk_reason: "sandbox.opaque_shell".to_owned(),
            pattern_key: String::new(),
            operator_explanation: "native.shell.run".to_owned(),
            cwd_relative: Some("crates/app".to_owned()),
            timeout_secs: Some(300),
            classification: Some("read".to_owned()),
            execpolicy_family: Some("git_read".to_owned()),
            execpolicy_digest: Some("sha256:execpolicy".to_owned()),
        };
        let payload_json = serde_json::to_string(&payload).expect("payload json");
        let context =
            approval_display_context_from_payload_json(&payload_json).expect("display context");
        let identity = PermissionIdentity {
            acp_session_id: "acp-1".into(),
            zen_session_id: "zen-1".into(),
            turn_id: "turn-1".into(),
            tool_call_id: "tool-1".into(),
            approval_request_id: "approval-1".into(),
            decision_request_id: "decision-1".into(),
            cleanup_request_id: "cleanup-1".into(),
        };
        let request =
            build_permission_request_with_session_and_context(&identity, false, Some(&context))
                .expect("permission request");
        let fields = &request.tool_call.fields;
        let title = fields.title.as_deref().expect("title");
        assert!(title.contains("[cwd: crates/app]"), "{title}");
        assert!(title.contains("[timeout: 300s]"), "{title}");
        let raw_input = fields.raw_input.as_ref().expect("raw_input").to_string();
        assert!(raw_input.contains("[cwd: crates/app]"), "{raw_input}");
        assert!(raw_input.contains("[timeout: 300s]"), "{raw_input}");
        assert!(!title.contains("sk-secret"), "{title}");
        assert!(!raw_input.contains("sk-secret"), "{raw_input}");
        assert!(!raw_input.contains("Bearer sk-secret"), "{raw_input}");
        assert_eq!(request.options.len(), 2);
        assert_eq!(
            request.options[0].option_id.0.as_ref(),
            ALLOW_ONCE_OPTION_ID
        );
        assert_eq!(
            request.options[1].option_id.0.as_ref(),
            REJECT_ONCE_OPTION_ID
        );

        let session_request =
            build_permission_request_with_session_and_context(&identity, true, Some(&context))
                .expect("session permission request");
        assert_eq!(session_request.options.len(), 3);
        assert_eq!(
            session_request.options[0].option_id.0.as_ref(),
            ALLOW_SESSION_OPTION_ID
        );
        assert_eq!(
            session_request.tool_call.fields.title.as_deref(),
            Some(title)
        );

        let plain = build_permission_request_with_session(&identity, false)
            .expect("plain permission request");
        assert!(plain.tool_call.fields.title.is_none());
        assert!(plain.tool_call.fields.raw_input.is_none());
        assert_eq!(plain.options.len(), 2);
    }

    #[test]
    fn permission_request_preserves_security_tags_for_long_command_and_keeps_raw_input_object() {
        let long_cmd = format!(
            "python -c '{}' --token 'Bearer sk-secret-long'",
            "x".repeat(600)
        );
        let payload = zen_agent_domain::ApprovalRequiredPayload {
            approval_request_id: "approval-2".to_owned(),
            task_id: "task-2".to_owned(),
            session_id: "session-2".to_owned(),
            turn_id: "turn-2".to_owned(),
            tool_call_id: "tool-2".to_owned(),
            approval_state: "PENDING".to_owned(),
            expires_at: None,
            requested_action: "native.shell.run".to_owned(),
            reason: "sandbox.opaque_shell".to_owned(),
            command: Some(long_cmd),
            path: None,
            workspace_root: None,
            sandbox_profile_name: "windows_native".to_owned(),
            estimated_tool_units: 0,
            risk_reason: "sandbox.opaque_shell".to_owned(),
            pattern_key: String::new(),
            operator_explanation: "native.shell.run".to_owned(),
            cwd_relative: Some("crates/app".to_owned()),
            timeout_secs: Some(300),
            classification: Some("write".to_owned()),
            execpolicy_family: Some("git_write".to_owned()),
            execpolicy_digest: Some("sha256:execpolicy".to_owned()),
        };
        let payload_json = serde_json::to_string(&payload).expect("payload json");
        let context =
            approval_display_context_from_payload_json(&payload_json).expect("display context");
        assert!(context.title.len() <= 512, "{}", context.title.len());
        assert!(context.title.contains("[cwd: crates/app]"), "{}", context.title);
        assert!(context.title.contains("[timeout: 300s]"), "{}", context.title);
        assert!(context.title.contains("[classification: write]"), "{}", context.title);
        assert!(context.title.contains("[execpolicy: git_write]"), "{}", context.title);
        assert!(!context.title.contains("sk-secret-long"), "{}", context.title);
        assert!(context.raw_input.is_object(), "{:?}", context.raw_input);
        assert!(!context.raw_input.to_string().contains("sk-secret-long"));
    }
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
