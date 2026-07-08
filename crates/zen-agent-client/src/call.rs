use crate::error::ClientError;
use serde_json::{json, Map, Value};
use zen_agent_proto::control::{
    health_control_client::HealthControlClient, runtime_control_client::RuntimeControlClient,
    session_control_client::SessionControlClient, GetSessionRequest, GetSessionShellRequest,
    GetVersionRequest, HealthCheckRequest,
};

pub const READONLY_CALL_METHODS: &[&str] = &[
    "HealthControl.Check",
    "RuntimeControl.GetVersion",
    "SessionControl.GetSessionShell",
    "SessionControl.GetSession",
];

pub fn validate_call_params_object(params: Value) -> Result<Map<String, Value>, ClientError> {
    match params {
        Value::Object(map) => Ok(map),
        _ => Err(ClientError::RpcFailed {
            code: "INVALID_PARAMS".to_owned(),
            message: "--params must be a JSON object".to_owned(),
        }),
    }
}

fn require_no_params(method: &str, params: Map<String, Value>) -> Result<(), ClientError> {
    if params.is_empty() {
        return Ok(());
    }
    Err(ClientError::RpcFailed {
        code: "INVALID_PARAMS".to_owned(),
        message: format!("{method} does not accept params"),
    })
}

fn require_string_param(
    method: &str,
    params: &Map<String, Value>,
    name: &str,
) -> Result<String, ClientError> {
    params
        .get(name)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| ClientError::RpcFailed {
            code: "INVALID_PARAMS".to_owned(),
            message: format!("{method} requires string field {name}"),
        })
}

pub async fn call_readonly_rpc(
    endpoint: String,
    method: &str,
    params: Value,
) -> Result<Value, ClientError> {
    if !READONLY_CALL_METHODS.contains(&method) {
        return Err(ClientError::RpcFailed {
            code: "UNKNOWN_METHOD".to_owned(),
            message: format!("method {method} is not allowed in zen call v0.12.0"),
        });
    }

    let params = validate_call_params_object(params)?;

    match method {
        "HealthControl.Check" => {
            require_no_params(method, params)?;
            let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
            let mut client = HealthControlClient::new(channel);
            let reply = client
                .check(HealthCheckRequest {})
                .await
                .map_err(crate::connect::map_status)?
                .into_inner();
            Ok(json!({
                "method": method,
                "service_name": reply.service_name,
                "status": reply.status
            }))
        }
        "RuntimeControl.GetVersion" => {
            require_no_params(method, params)?;
            let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
            let mut client = RuntimeControlClient::new(channel);
            let reply = client
                .get_version(GetVersionRequest {})
                .await
                .map_err(crate::connect::map_status)?
                .into_inner();
            Ok(json!({
                "method": method,
                "crate_version": reply.crate_version,
                "protocol_version": reply.protocol_version,
                "phase": reply.phase
            }))
        }
        "SessionControl.GetSessionShell" => {
            require_no_params(method, params)?;
            let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
            let mut client = SessionControlClient::new(channel);
            let reply = client
                .get_session_shell(GetSessionShellRequest {})
                .await
                .map_err(crate::connect::map_status)?
                .into_inner();
            Ok(json!({
                "method": method,
                "session_store_ready": reply.session_store_ready,
                "supported_rpcs": reply.supported_rpcs
            }))
        }
        "SessionControl.GetSession" => {
            let session_id = require_string_param(method, &params, "session_id")?;
            let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
            let mut client = SessionControlClient::new(channel);
            let reply = client
                .get_session(GetSessionRequest { session_id })
                .await
                .map_err(crate::connect::map_status)?
                .into_inner();
            Ok(json!({
                "method": method,
                "session_id": reply.session_id,
                "lifecycle_state": reply.lifecycle_state,
                "workspace_id": reply.workspace_id,
                "runtime_event_count": reply.runtime_event_count,
                "last_event_type": reply.last_event_type
            }))
        }
        _ => unreachable!("READONLY_CALL_METHODS and call_readonly_rpc match arms diverged"),
    }
}
