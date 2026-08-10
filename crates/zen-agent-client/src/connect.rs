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
        code: status.code().to_string(),
        message: redact_sensitive(status.message()),
    }
}
