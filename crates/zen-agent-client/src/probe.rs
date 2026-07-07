use crate::error::{validate_endpoint, ClientError};
use std::time::Duration;
use zen_agent_proto::control::health_control_client::HealthControlClient;
use zen_agent_proto::control::HealthCheckRequest;

pub async fn probe_service(endpoint: &str, timeout: Duration) -> Result<(), ClientError> {
    validate_endpoint(endpoint)?;
    let endpoint_owned = endpoint.to_owned();

    let connect = tokio::time::timeout(
        timeout,
        HealthControlClient::connect(endpoint_owned.clone()),
    )
    .await;

    let mut client = match connect {
        Ok(Ok(client)) => client,
        Ok(Err(_)) => {
            return Err(ClientError::Unreachable {
                endpoint: endpoint_owned,
            });
        }
        Err(_) => {
            return Err(ClientError::Timeout {
                endpoint: endpoint_owned,
            });
        }
    };

    let check = tokio::time::timeout(timeout, client.check(HealthCheckRequest {})).await;

    match check {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(status)) => Err(ClientError::RpcFailed {
            code: status.code().to_string(),
            message: status.message().to_owned(),
        }),
        Err(_) => Err(ClientError::Timeout {
            endpoint: endpoint_owned,
        }),
    }
}
