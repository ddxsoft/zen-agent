use std::path::PathBuf;

use async_trait::async_trait;
use zen_agent_client::{
    ApprovalResponseSnapshot, ApprovalScopeSnapshot, CancelTurnRequestSnapshot, CancelTurnSnapshot,
    ChatEventLoopConfig, ChatEventWatcher, ChatSessionDriver, ClientError, RuntimeEventSnapshot,
    ScopedApprovalResponseRequest, SessionSnapshot, SubmitPromptSnapshot,
};

use crate::{
    cancel::CancelTurnInput,
    error::{BridgeError, BridgeErrorKind},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedResourcePath {
    pub canonical_path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalDecisionInput {
    pub approval_scope: ApprovalScopeSnapshot,
    pub approval_request_id: String,
    pub zen_session_id: String,
    pub turn_id: String,
    pub tool_call_id: String,
    pub request_id: String,
    pub decision: String,
    pub note: String,
}

#[async_trait]
pub trait ZenSessionPort: Send + Sync {
    async fn start_session(
        &self,
        working_directory: PathBuf,
    ) -> Result<SessionSnapshot, BridgeError>;

    async fn validate_session_resource_path(
        &self,
        zen_session_id: &str,
        candidate: PathBuf,
    ) -> Result<ValidatedResourcePath, BridgeError>;
}

#[async_trait]
pub trait ZenEventWatcher: Send {
    async fn next_batch(&mut self) -> Result<Vec<RuntimeEventSnapshot>, BridgeError>;
}

#[async_trait]
pub trait ZenTurnPort: Send + Sync {
    async fn establish_event_watcher(
        &self,
        zen_session_id: &str,
        after_sequence_no: u64,
    ) -> Result<Box<dyn ZenEventWatcher>, BridgeError>;

    async fn submit_prompt_with_turn(
        &self,
        zen_session_id: &str,
        turn_id: &str,
        prompt_text: String,
    ) -> Result<SubmitPromptSnapshot, BridgeError>;

    async fn respond_approval(
        &self,
        input: ApprovalDecisionInput,
    ) -> Result<ApprovalResponseSnapshot, BridgeError>;

    async fn cancel_turn(&self, input: CancelTurnInput) -> Result<CancelTurnSnapshot, BridgeError>;
}

#[derive(Debug, Clone)]
pub struct ZenGrpcSessionClient {
    endpoint: String,
}

impl ZenGrpcSessionClient {
    pub fn new(endpoint: impl Into<String>) -> Self {
        Self {
            endpoint: endpoint.into(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ZenGrpcTurnClient {
    endpoint: String,
}

impl ZenGrpcTurnClient {
    pub fn new(endpoint: impl Into<String>) -> Self {
        Self {
            endpoint: endpoint.into(),
        }
    }
}

pub(crate) struct ZenGrpcSkillClient {
    endpoint: String,
    client: tokio::sync::OnceCell<zen_agent_client::SkillClient>,
}

impl ZenGrpcSkillClient {
    pub(crate) fn new(endpoint: String) -> Self {
        Self {
            endpoint,
            client: tokio::sync::OnceCell::new(),
        }
    }

    pub(crate) async fn client(&self) -> Result<&zen_agent_client::SkillClient, BridgeError> {
        self.client
            .get_or_try_init(|| async {
                zen_agent_client::SkillClient::connect(&self.endpoint)
                    .await
                    .map_err(map_skill_client_error)
            })
            .await
    }
}

pub(crate) fn map_skill_client_error(error: ClientError) -> BridgeError {
    match &error {
        ClientError::RpcFailed { code, .. } if code == "ABORTED" => BridgeError::new(
            BridgeErrorKind::SessionConflict,
            "acp.skills.revision_conflict",
        ),
        ClientError::RpcFailed { code, .. }
            if matches!(
                code.as_str(),
                "INVALID_ARGUMENT" | "NOT_FOUND" | "FAILED_PRECONDITION"
            ) =>
        {
            BridgeError::new(
                BridgeErrorKind::InvalidParams,
                "acp.skills.request_rejected",
            )
        }
        ClientError::RpcFailed { code, .. } if code == "PERMISSION_DENIED" => {
            BridgeError::new(BridgeErrorKind::Unsupported, "acp.skills.permission_denied")
        }
        _ => map_turn_client_error(error),
    }
}

struct GrpcEventWatcher {
    inner: ChatEventWatcher,
}

#[async_trait]
impl ZenEventWatcher for GrpcEventWatcher {
    async fn next_batch(&mut self) -> Result<Vec<RuntimeEventSnapshot>, BridgeError> {
        self.inner
            .next_batch()
            .await
            .map(|batch| batch.events)
            .map_err(map_turn_client_error)
    }
}

#[async_trait]
impl ZenTurnPort for ZenGrpcTurnClient {
    async fn establish_event_watcher(
        &self,
        zen_session_id: &str,
        after_sequence_no: u64,
    ) -> Result<Box<dyn ZenEventWatcher>, BridgeError> {
        let driver = ChatSessionDriver::new(self.endpoint.clone(), zen_session_id.to_owned());
        let mut watcher = driver
            .watch_events(after_sequence_no, ChatEventLoopConfig::default())
            .await
            .map_err(map_turn_client_error)?;
        watcher.establish().await.map_err(map_turn_client_error)?;
        Ok(Box::new(GrpcEventWatcher { inner: watcher }))
    }

    async fn submit_prompt_with_turn(
        &self,
        zen_session_id: &str,
        turn_id: &str,
        prompt_text: String,
    ) -> Result<SubmitPromptSnapshot, BridgeError> {
        zen_agent_client::submit_acp_prompt(
            self.endpoint.clone(),
            zen_session_id.to_owned(),
            turn_id.to_owned(),
            prompt_text,
            Vec::new(),
        )
        .await
        .map_err(map_turn_client_error)
    }

    async fn respond_approval(
        &self,
        input: ApprovalDecisionInput,
    ) -> Result<ApprovalResponseSnapshot, BridgeError> {
        zen_agent_client::respond_approval_scoped(
            self.endpoint.clone(),
            ScopedApprovalResponseRequest {
                approval_request_id: input.approval_request_id,
                session_id: input.zen_session_id,
                turn_id: input.turn_id,
                tool_call_id: input.tool_call_id,
                request_id: input.request_id,
                decision: input.decision,
                note: input.note,
                approval_scope: input.approval_scope,
            },
        )
        .await
        .map_err(map_turn_client_error)
    }

    async fn cancel_turn(&self, input: CancelTurnInput) -> Result<CancelTurnSnapshot, BridgeError> {
        zen_agent_client::cancel_turn(
            self.endpoint.clone(),
            CancelTurnRequestSnapshot {
                session_id: input.identity.zen_session_id,
                turn_id: input.identity.turn_id,
                reason: input.reason,
                request_id: input.identity.cancel_request_id,
            },
        )
        .await
        .map_err(map_cancel_client_error)
    }
}

#[async_trait]
impl ZenSessionPort for ZenGrpcSessionClient {
    async fn start_session(
        &self,
        working_directory: PathBuf,
    ) -> Result<SessionSnapshot, BridgeError> {
        zen_agent_client::start_session_in_directory(self.endpoint.clone(), working_directory)
            .await
            .map_err(map_client_error)
    }

    async fn validate_session_resource_path(
        &self,
        zen_session_id: &str,
        candidate: PathBuf,
    ) -> Result<ValidatedResourcePath, BridgeError> {
        let validated = zen_agent_client::validate_session_resource_path(
            self.endpoint.clone(),
            zen_session_id.to_owned(),
            candidate,
        )
        .await
        .map_err(map_resource_client_error)?;
        Ok(ValidatedResourcePath {
            canonical_path: validated.canonical_path,
        })
    }
}

fn map_resource_client_error(error: ClientError) -> BridgeError {
    match error {
        ClientError::RpcFailed { code, .. } if code == "UNAUTHENTICATED" => BridgeError::new(
            BridgeErrorKind::Internal,
            "zen.auth.required: run zen --endpoint <service-address> auth login, then retry",
        ),
        ClientError::RpcFailed { code, message }
            if code == "FAILED_PRECONDITION" && message.contains("credential.setup_needed") =>
        {
            BridgeError::new(
                BridgeErrorKind::Internal,
                "zen.auth.storage_unavailable: configure system protected credential storage",
            )
        }

        ClientError::RpcFailed { code, .. }
            if code.to_ascii_lowercase().contains("not implemented") =>
        {
            BridgeError::new(
                BridgeErrorKind::UnsupportedContent,
                "acp.content.file_resource.unsupported",
            )
        }
        ClientError::RpcFailed { code, .. } if code.to_ascii_lowercase().contains("not found") => {
            BridgeError::new(BridgeErrorKind::SessionNotFound, "acp.session.not_found")
        }
        ClientError::RpcFailed { code, .. }
            if code.to_ascii_lowercase().contains("unavailable")
                || code.to_ascii_lowercase().contains("deadline exceeded") =>
        {
            BridgeError::new(
                BridgeErrorKind::ServiceUnavailable,
                "zen.service.unavailable",
            )
        }
        ClientError::RpcFailed { code, .. }
            if code.to_ascii_lowercase().contains("invalid argument") =>
        {
            BridgeError::new(
                BridgeErrorKind::UnsupportedContent,
                "acp.content.file_resource.rejected",
            )
        }
        ClientError::Unreachable { .. }
        | ClientError::InvalidEndpoint { .. }
        | ClientError::Timeout { .. } => BridgeError::new(
            BridgeErrorKind::ServiceUnavailable,
            "zen.service.unavailable",
        ),
        ClientError::RpcFailed { .. } | ClientError::InvalidResponse { .. } => {
            BridgeError::new(BridgeErrorKind::Internal, "zen.resource_path.failed")
        }
    }
}

fn map_turn_client_error(error: ClientError) -> BridgeError {
    match error {
        ClientError::RpcFailed { code, .. } if code == "UNAUTHENTICATED" => BridgeError::new(
            BridgeErrorKind::Internal,
            "zen.auth.required: run zen --endpoint <service-address> auth login, then retry",
        ),
        ClientError::RpcFailed { code, message }
            if code == "FAILED_PRECONDITION" && message.contains("credential.setup_needed") =>
        {
            BridgeError::new(
                BridgeErrorKind::Internal,
                "zen.auth.storage_unavailable: configure system protected credential storage",
            )
        }

        ClientError::Unreachable { .. }
        | ClientError::InvalidEndpoint { .. }
        | ClientError::Timeout { .. } => BridgeError::new(
            BridgeErrorKind::ServiceUnavailable,
            "zen.service.unavailable",
        ),
        ClientError::RpcFailed { code, .. }
            if code.to_ascii_lowercase().contains("unavailable")
                || code.to_ascii_lowercase().contains("deadline exceeded") =>
        {
            BridgeError::new(
                BridgeErrorKind::ServiceUnavailable,
                "zen.service.unavailable",
            )
        }
        ClientError::RpcFailed { code, .. }
            if code.to_ascii_lowercase().contains("invalid argument") =>
        {
            BridgeError::new(BridgeErrorKind::InvalidParams, "zen.turn.invalid")
        }
        ClientError::RpcFailed { code, .. }
            if code.to_ascii_lowercase().contains("already exists")
                || code.to_ascii_lowercase().contains("failed precondition")
                || code.to_ascii_lowercase().contains("aborted") =>
        {
            BridgeError::new(BridgeErrorKind::SessionConflict, "zen.turn.conflict")
        }
        ClientError::RpcFailed { code, .. } if code.to_ascii_lowercase().contains("not found") => {
            BridgeError::new(BridgeErrorKind::SessionNotFound, "zen.session.not_found")
        }
        ClientError::RpcFailed { .. } | ClientError::InvalidResponse { .. } => {
            BridgeError::new(BridgeErrorKind::Internal, "zen.turn.failed")
        }
    }
}

fn map_cancel_client_error(error: ClientError) -> BridgeError {
    match error {
        ClientError::RpcFailed { code, .. } if code == "UNAUTHENTICATED" => BridgeError::new(
            BridgeErrorKind::Internal,
            "zen.auth.required: run zen --endpoint <service-address> auth login, then retry",
        ),
        ClientError::RpcFailed { code, message }
            if code == "FAILED_PRECONDITION" && message.contains("credential.setup_needed") =>
        {
            BridgeError::new(
                BridgeErrorKind::Internal,
                "zen.auth.storage_unavailable: configure system protected credential storage",
            )
        }

        ClientError::Unreachable { .. }
        | ClientError::InvalidEndpoint { .. }
        | ClientError::Timeout { .. } => BridgeError::new(
            BridgeErrorKind::ServiceUnavailable,
            "zen.service.unavailable",
        ),
        ClientError::RpcFailed { code, .. }
            if code.to_ascii_lowercase().contains("unavailable")
                || code.to_ascii_lowercase().contains("deadline exceeded") =>
        {
            BridgeError::new(
                BridgeErrorKind::ServiceUnavailable,
                "zen.service.unavailable",
            )
        }
        ClientError::RpcFailed { code, .. }
            if code.to_ascii_lowercase().contains("invalid argument") =>
        {
            BridgeError::new(BridgeErrorKind::InvalidParams, "zen.turn.invalid")
        }
        ClientError::RpcFailed { code, .. } if code.to_ascii_lowercase().contains("not found") => {
            BridgeError::new(BridgeErrorKind::SessionNotFound, "zen.session.not_found")
        }
        ClientError::RpcFailed { .. } | ClientError::InvalidResponse { .. } => {
            BridgeError::new(BridgeErrorKind::Internal, "zen.turn.cancel_failed")
        }
    }
}

fn map_client_error(error: ClientError) -> BridgeError {
    match error {
        ClientError::RpcFailed { code, .. } if code == "UNAUTHENTICATED" => BridgeError::new(
            BridgeErrorKind::Internal,
            "zen.auth.required: run zen --endpoint <service-address> auth login, then retry",
        ),
        ClientError::RpcFailed { code, message }
            if code == "FAILED_PRECONDITION" && message.contains("credential.setup_needed") =>
        {
            BridgeError::new(
                BridgeErrorKind::Internal,
                "zen.auth.storage_unavailable: configure system protected credential storage",
            )
        }

        ClientError::RpcFailed { code, message }
            if code.to_ascii_lowercase().contains("invalid argument")
                || code.to_ascii_lowercase().contains("invalid_argument")
                || code.to_ascii_lowercase().contains("invalidargument") =>
        {
            BridgeError::new(
                BridgeErrorKind::InvalidParams,
                map_working_directory_code(&message),
            )
        }
        ClientError::Unreachable { .. }
        | ClientError::InvalidEndpoint { .. }
        | ClientError::Timeout { .. } => BridgeError::new(
            BridgeErrorKind::ServiceUnavailable,
            "zen.service.unavailable",
        ),
        ClientError::RpcFailed { .. } | ClientError::InvalidResponse { .. } => {
            BridgeError::new(BridgeErrorKind::Internal, "zen.session.create_failed")
        }
    }
}

fn map_working_directory_code(message: &str) -> &'static str {
    match message {
        "session.working_directory.must_be_absolute" => {
            "session.working_directory.must_be_absolute"
        }
        "session.working_directory.not_found" => "session.working_directory.not_found",
        "session.working_directory.not_directory" => "session.working_directory.not_directory",
        "session.working_directory.outside_authorization_root" => {
            "session.working_directory.outside_authorization_root"
        }
        _ => "session.working_directory.invalid",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rpc(code: &str, message: &str) -> ClientError {
        ClientError::RpcFailed {
            code: code.to_owned(),
            message: message.to_owned(),
        }
    }

    #[test]
    fn resource_client_error_recognizes_tonic_display_codes() {
        assert_eq!(
            map_resource_client_error(rpc(
                "Operation is not implemented or not supported",
                "unused",
            ))
            .kind(),
            BridgeErrorKind::UnsupportedContent
        );
        assert_eq!(
            map_resource_client_error(rpc("Some requested entity was not found", "unused",)).kind(),
            BridgeErrorKind::SessionNotFound
        );
        assert_eq!(
            map_resource_client_error(rpc("Client specified an invalid argument", "unused",))
                .kind(),
            BridgeErrorKind::UnsupportedContent
        );
    }

    #[test]
    fn session_client_error_recognizes_tonic_invalid_argument_description() {
        let error = map_client_error(rpc(
            "Client specified an invalid argument",
            "session.working_directory.not_found",
        ));

        assert_eq!(error.kind(), BridgeErrorKind::InvalidParams);
        assert_eq!(error.public_code(), "session.working_directory.not_found");
    }
}
