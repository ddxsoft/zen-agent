use std::fmt;

use agent_client_protocol::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BridgeErrorKind {
    InvalidParams,
    Unsupported,
    UnsupportedContent,
    ServiceUnavailable,
    SessionConflict,
    SessionCapacity,
    SessionNotFound,
    Quarantined,
    ConnectionBusy,
    ResourceLimit,
    TransportClosed,
    Internal,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BridgeError {
    kind: BridgeErrorKind,
    public_code: &'static str,
}

impl BridgeError {
    pub const fn new(kind: BridgeErrorKind, public_code: &'static str) -> Self {
        Self { kind, public_code }
    }

    pub const fn kind(&self) -> BridgeErrorKind {
        self.kind
    }

    pub const fn public_code(&self) -> &'static str {
        self.public_code
    }

    pub const fn is_retryable_service_unavailable(&self) -> bool {
        matches!(self.kind, BridgeErrorKind::ServiceUnavailable)
    }

    pub fn into_rpc_error(self) -> Error {
        let mut error = match self.kind {
            BridgeErrorKind::InvalidParams
            | BridgeErrorKind::Unsupported
            | BridgeErrorKind::UnsupportedContent
            | BridgeErrorKind::SessionConflict
            | BridgeErrorKind::SessionCapacity
            | BridgeErrorKind::Quarantined
            | BridgeErrorKind::ConnectionBusy
            | BridgeErrorKind::ResourceLimit => Error::invalid_params(),
            BridgeErrorKind::SessionNotFound => Error::resource_not_found(None),
            BridgeErrorKind::ServiceUnavailable
            | BridgeErrorKind::TransportClosed
            | BridgeErrorKind::Internal => Error::internal_error(),
        };
        error.message = self.public_code.to_owned();
        error
    }
}

impl fmt::Display for BridgeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.public_code)
    }
}

impl std::error::Error for BridgeError {}

pub fn method_not_found_error() -> Error {
    Error::method_not_found()
}
