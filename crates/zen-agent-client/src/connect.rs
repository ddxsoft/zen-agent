use crate::error::{redact_sensitive, validate_endpoint, ClientError};
use tonic::transport::Channel;

pub async fn connect_channel(endpoint: &str) -> Result<Channel, ClientError> {
    validate_endpoint(endpoint)?;
    let endpoint_owned = endpoint.to_owned();
    tonic::transport::Endpoint::from_shared(endpoint_owned.clone())
        .map_err(|err| ClientError::InvalidEndpoint {
            endpoint: endpoint_owned.clone(),
            reason: err.to_string(),
        })?
        .connect()
        .await
        .map_err(|_| ClientError::Unreachable {
            endpoint: endpoint_owned,
        })
}

pub fn connect_channel_lazy(endpoint: &str) -> Result<Channel, ClientError> {
    validate_endpoint(endpoint)?;
    let endpoint_owned = endpoint.to_owned();
    tonic::transport::Endpoint::from_shared(endpoint_owned.clone())
        .map_err(|err| ClientError::InvalidEndpoint {
            endpoint: endpoint_owned,
            reason: err.to_string(),
        })
        .map(|endpoint| endpoint.connect_lazy())
}

pub fn map_status(status: tonic::Status) -> ClientError {
    ClientError::RpcFailed {
        code: match status.code() {
            tonic::Code::Ok => "OK",
            tonic::Code::Cancelled => "CANCELLED",
            tonic::Code::Unknown => "UNKNOWN",
            tonic::Code::InvalidArgument => "INVALID_ARGUMENT",
            tonic::Code::DeadlineExceeded => "DEADLINE_EXCEEDED",
            tonic::Code::NotFound => "NOT_FOUND",
            tonic::Code::AlreadyExists => "ALREADY_EXISTS",
            tonic::Code::PermissionDenied => "PERMISSION_DENIED",
            tonic::Code::ResourceExhausted => "RESOURCE_EXHAUSTED",
            tonic::Code::FailedPrecondition => "FAILED_PRECONDITION",
            tonic::Code::Aborted => "ABORTED",
            tonic::Code::OutOfRange => "OUT_OF_RANGE",
            tonic::Code::Unimplemented => "UNIMPLEMENTED",
            tonic::Code::Internal => "INTERNAL",
            tonic::Code::Unavailable => "UNAVAILABLE",
            tonic::Code::DataLoss => "DATA_LOSS",
            tonic::Code::Unauthenticated => "UNAUTHENTICATED",
        }
        .to_owned(),
        message: redact_sensitive(status.message()),
    }
}
