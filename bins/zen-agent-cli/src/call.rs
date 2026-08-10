use anyhow::Result;
use serde_json::Value;

pub async fn run_call_command(endpoint: String, method: String, params: String) -> Result<String> {
    let data = run_call_typed(endpoint, method, params).await?;
    crate::json_output::success_envelope(data)
}

pub async fn run_call_typed(endpoint: String, method: String, params: String) -> Result<Value> {
    let params = parse_call_params(params)?;
    Ok(zen_agent_client::call_readonly_rpc(endpoint, &method, params).await?)
}

fn parse_call_params(params: String) -> Result<Value> {
    serde_json::from_str::<Value>(&params).map_err(|err| {
        zen_agent_client::ClientError::RpcFailed {
            code: "INVALID_PARAMS".to_owned(),
            message: format!("--params must be valid JSON: {err}"),
        }
        .into()
    })
}
