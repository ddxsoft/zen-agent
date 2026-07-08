use crate::error::ClientError;
use crate::mapping::{
    map_aggregated_diagnostics_snapshot, map_canary_promotion_record_snapshot,
    map_readiness_snapshot, map_reduction_metrics_rollup_key,
    map_reduction_metrics_rollup_snapshot,
};
use crate::snapshots::{
    AggregatedDiagnosticsSnapshot, CanaryPromotionRecordSnapshot, ReadinessCommand,
    ReadinessSnapshot, RecordCanaryPromotionAssessmentInput, ReductionMetricsRollupSnapshot,
};
use zen_agent_proto::control::{
    diagnostics_control_client::DiagnosticsControlClient, GetAggregatedDiagnosticsRequest,
    GetCanaryPromotionAssessmentRequest, GetReadinessRequest, GetWorkspaceReductionMetricsRequest,
    ListCanaryPromotionAssessmentsRequest, RecordCanaryPromotionAssessmentRequest,
};

pub async fn fetch_aggregated_diagnostics(
    endpoint: String,
    session_id: Option<String>,
    goal_id: Option<String>,
    channel_adapter_id: Option<String>,
    limit: usize,
) -> Result<AggregatedDiagnosticsSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut diagnostics = DiagnosticsControlClient::new(channel);
    let reply = diagnostics
        .get_aggregated_diagnostics(GetAggregatedDiagnosticsRequest {
            session_id: session_id.unwrap_or_default(),
            goal_id: goal_id.unwrap_or_default(),
            channel_adapter_id: channel_adapter_id.unwrap_or_default(),
            limit: limit as u32,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    reply
        .snapshot
        .map(map_aggregated_diagnostics_snapshot)
        .ok_or_else(|| ClientError::RpcFailed {
            code: "MISSING_FIELD".to_owned(),
            message: "aggregated diagnostics not returned".to_owned(),
        })
}

pub async fn fetch_workspace_reduction_metrics(
    endpoint: String,
    workspace_id: String,
    window_start_unix_secs: i64,
    window_end_unix_secs: i64,
) -> Result<Vec<ReductionMetricsRollupSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut diagnostics = DiagnosticsControlClient::new(channel);
    let reply = diagnostics
        .get_workspace_reduction_metrics(GetWorkspaceReductionMetricsRequest {
            workspace_id,
            window_start_unix_secs,
            window_end_unix_secs,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply
        .rollups
        .into_iter()
        .map(map_reduction_metrics_rollup_snapshot)
        .collect())
}

pub async fn record_canary_promotion_assessment(
    endpoint: String,
    input: RecordCanaryPromotionAssessmentInput,
) -> Result<CanaryPromotionRecordSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut diagnostics = DiagnosticsControlClient::new(channel);
    let reply = diagnostics
        .record_canary_promotion_assessment(RecordCanaryPromotionAssessmentRequest {
            workspace_id: input.workspace_id,
            baseline_key: Some(map_reduction_metrics_rollup_key(input.baseline_key)),
            canary_key: Some(map_reduction_metrics_rollup_key(input.canary_key)),
            baseline_window_start_unix_secs: input.baseline_window_start_unix_secs,
            baseline_window_end_unix_secs: input.baseline_window_end_unix_secs,
            canary_window_start_unix_secs: input.canary_window_start_unix_secs,
            canary_window_end_unix_secs: input.canary_window_end_unix_secs,
            rollback_owner: input.rollback_owner,
            operator_note: input.operator_note,
            intent: input.intent,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    reply
        .record
        .map(map_canary_promotion_record_snapshot)
        .ok_or_else(|| ClientError::RpcFailed {
            code: "MISSING_FIELD".to_owned(),
            message: "canary promotion assessment record not returned".to_owned(),
        })
}

pub async fn get_canary_promotion_assessment(
    endpoint: String,
    record_id: String,
) -> Result<Option<CanaryPromotionRecordSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut diagnostics = DiagnosticsControlClient::new(channel);
    let reply = diagnostics
        .get_canary_promotion_assessment(GetCanaryPromotionAssessmentRequest { record_id })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.record.map(map_canary_promotion_record_snapshot))
}

pub async fn list_canary_promotion_assessments(
    endpoint: String,
    workspace_id: String,
    limit: usize,
) -> Result<Vec<CanaryPromotionRecordSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut diagnostics = DiagnosticsControlClient::new(channel);
    let reply = diagnostics
        .list_canary_promotion_assessments(ListCanaryPromotionAssessmentsRequest {
            workspace_id,
            limit: limit as u32,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply
        .records
        .into_iter()
        .map(map_canary_promotion_record_snapshot)
        .collect())
}

pub async fn get_readiness(
    endpoint: String,
    command: ReadinessCommand,
) -> Result<ReadinessSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut diagnostics = DiagnosticsControlClient::new(channel);
    let reply = diagnostics
        .get_readiness(GetReadinessRequest {
            session_id: command.session_id,
            prompt_text: command.prompt_text.unwrap_or_default(),
            skill_names: command.skill_names,
            shell_command: command.shell_command.unwrap_or_default(),
            path: command.path.unwrap_or_default(),
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    reply
        .snapshot
        .map(map_readiness_snapshot)
        .ok_or_else(|| ClientError::RpcFailed {
            code: "MISSING_FIELD".to_owned(),
            message: "readiness snapshot not returned".to_owned(),
        })
}
