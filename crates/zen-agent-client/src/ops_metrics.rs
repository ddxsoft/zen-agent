use zen_agent_domain::{
    OpsMetricsFilter, OpsMetricsReport, OPS_METRICS_SCHEMA_VERSION,
};
use zen_agent_proto::control::{
    runtime_control_client::RuntimeControlClient, ExportOpsMetricsRequest,
};

use crate::ClientError;

/// Exports the read-only `zen.ops.metrics/v1` report over the runtime control
/// RPC, rejecting malformed or wrong-schema replies.
pub async fn export_ops_metrics(
    endpoint: String,
    query: OpsMetricsFilter,
) -> Result<OpsMetricsReport, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut runtime = RuntimeControlClient::new(channel);
    let reply = runtime
        .export_ops_metrics(ExportOpsMetricsRequest {
            workspace_id: query.workspace_id,
            session_id: query.session_id,
            intent_id: query.intent_id,
            since: query.since,
            until: query.until,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    let report: OpsMetricsReport = serde_json::from_str(&reply.report_json).map_err(|error| {
        ClientError::InvalidResponse {
            message: format!("ops metrics report is not valid JSON: {error}"),
        }
    })?;
    if report.schema_version != OPS_METRICS_SCHEMA_VERSION {
        return Err(ClientError::InvalidResponse {
            message: format!(
                "unexpected ops metrics schema_version `{}`",
                report.schema_version
            ),
        });
    }
    Ok(report)
}
