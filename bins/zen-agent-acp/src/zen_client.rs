use std::path::PathBuf;

use async_trait::async_trait;
use zen_agent_client::{ClientError, SessionSnapshot};

use crate::error::{BridgeError, BridgeErrorKind};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedResourcePath {
    pub canonical_path: PathBuf,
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
        ClientError::RpcFailed { .. } => {
            BridgeError::new(BridgeErrorKind::Internal, "zen.resource_path.failed")
        }
    }
}

fn map_client_error(error: ClientError) -> BridgeError {
    match error {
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
        ClientError::RpcFailed { .. } => {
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
