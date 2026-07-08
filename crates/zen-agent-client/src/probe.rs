use crate::error::{validate_endpoint, ClientError};
use std::time::Duration;
use zen_agent_proto::control::health_control_client::HealthControlClient;
use zen_agent_proto::control::HealthCheckRequest;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_rpc_status_uses_shared_redaction() {
        let err = rpc_status_error(tonic::Status::unauthenticated(
            "approval_token=APPROVAL_TOKEN_M4_SENTINEL",
        ));
        match err {
            ClientError::RpcFailed { message, .. } => {
                assert!(!message.contains("APPROVAL_TOKEN_M4_SENTINEL"));
                assert!(message.contains("[REDACTED]"));
            }
            other => panic!("expected RpcFailed, got {other:?}"),
        }
    }
}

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
        Ok(Err(status)) => Err(rpc_status_error(status)),
        Err(_) => Err(ClientError::Timeout {
            endpoint: endpoint_owned,
        }),
    }
}

fn rpc_status_error(status: tonic::Status) -> ClientError {
    crate::connect::map_status(status)
}
