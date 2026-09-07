use crate::error::ClientError;
use crate::mapping::{
    map_goal_memory_link_snapshot, map_memory_evidence_snapshot, map_memory_importance_snapshot,
    map_memory_quality_snapshot, map_memory_recall_citation_snapshot,
};
use crate::snapshots::{
    GoalMemoryLinkSnapshot, MemoryEvidenceSnapshot, MemoryImportanceSnapshot,
    MemoryQualitySnapshot, MemoryRecallOnDemandSnapshot,
};
use zen_agent_proto::control::{
    memory_evidence_control_client::MemoryEvidenceControlClient,
    stewardship_control_client::StewardshipControlClient, CommitMemoryImportanceRequest,
    GetMemoryQualityRequest, ListGoalMemoryLinksRequest, ListMemoryEvidenceRequest,
    ListMemoryImportanceRequest, OverrideMemoryImportanceRequest, RecallMemoryOnDemandRequest,
};

pub async fn list_goal_memory_links(
    endpoint: String,
    goal_id: String,
    limit: usize,
) -> Result<Vec<GoalMemoryLinkSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut stewardship = StewardshipControlClient::new(channel);
    let reply = stewardship
        .list_goal_memory_links(ListGoalMemoryLinksRequest {
            goal_id,
            limit: limit as u32,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply
        .links
        .into_iter()
        .map(map_goal_memory_link_snapshot)
        .collect())
}

pub async fn list_memory_evidence(
    endpoint: String,
    workspace_id: String,
    goal_id: Option<String>,
    session_id: Option<String>,
    scope: String,
    limit: usize,
) -> Result<Vec<MemoryEvidenceSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut memory_evidence = MemoryEvidenceControlClient::new(channel);
    let reply = memory_evidence
        .list_memory_evidence(ListMemoryEvidenceRequest {
            workspace_id,
            goal_id: goal_id.unwrap_or_default(),
            session_id: session_id.unwrap_or_default(),
            scope,
            limit: limit as u32,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply
        .chunks
        .into_iter()
        .map(map_memory_evidence_snapshot)
        .collect())
}

#[allow(clippy::too_many_arguments)] // Public RPC helper mirrors the wire request fields.
pub async fn recall_memory_on_demand(
    endpoint: String,
    workspace_id: String,
    session_id: Option<String>,
    query_text: String,
    scopes: Vec<String>,
    limit: usize,
    min_score: Option<u32>,
    char_budget: Option<usize>,
) -> Result<MemoryRecallOnDemandSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut memory = MemoryEvidenceControlClient::new(channel);
    let reply = memory
        .recall_memory_on_demand(RecallMemoryOnDemandRequest {
            workspace_id,
            session_id,
            query_text,
            scopes,
            limit: limit as u32,
            min_score,
            char_budget: char_budget.map(|value| value as u32),
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(MemoryRecallOnDemandSnapshot {
        state: reply.state,
        reason: reply.reason,
        summary: reply.summary,
        citations: reply
            .citations
            .into_iter()
            .map(map_memory_recall_citation_snapshot)
            .collect(),
        rendered_chars: reply.rendered_chars,
        adapter_path: reply.adapter_path,
        candidate_count: reply.candidate_count,
        scored_count: reply.scored_count,
        post_min_score_count: reply.post_min_score_count,
        selected_count: reply.selected_count,
        zero_match_bucket: reply.zero_match_bucket,
        degraded_reason: reply.degraded_reason,
        top_result_breakdown: reply.top_result_breakdown,
    })
}

pub async fn list_memory_importance(
    endpoint: String,
    workspace_id: String,
    review_state: Option<String>,
    limit: usize,
) -> Result<Vec<MemoryImportanceSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut memory = MemoryEvidenceControlClient::new(channel);
    let reply = memory
        .list_memory_importance(ListMemoryImportanceRequest {
            workspace_id,
            review_state: review_state.unwrap_or_default(),
            limit: limit as u32,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply
        .records
        .into_iter()
        .map(map_memory_importance_snapshot)
        .collect())
}

pub async fn get_memory_quality(
    endpoint: String,
    workspace_id: String,
) -> Result<MemoryQualitySnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut memory = MemoryEvidenceControlClient::new(channel);
    let snapshot = memory
        .get_memory_quality(GetMemoryQualityRequest { workspace_id })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner()
        .snapshot
        .ok_or_else(|| ClientError::RpcFailed {
            code: "MISSING_FIELD".to_owned(),
            message: "missing memory quality snapshot".to_owned(),
        })?;
    Ok(map_memory_quality_snapshot(snapshot))
}

pub async fn commit_memory_importance(
    endpoint: String,
    workspace_id: String,
    memory_id: String,
    operator_note: String,
) -> Result<MemoryImportanceSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut memory = MemoryEvidenceControlClient::new(channel);
    let record = memory
        .commit_memory_importance(CommitMemoryImportanceRequest {
            workspace_id,
            memory_id,
            operator_note,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner()
        .record
        .ok_or_else(|| ClientError::RpcFailed {
            code: "MISSING_FIELD".to_owned(),
            message: "missing memory importance record".to_owned(),
        })?;
    Ok(map_memory_importance_snapshot(record))
}

pub async fn override_memory_importance(
    endpoint: String,
    workspace_id: String,
    memory_id: String,
    tag: String,
    operator_note: String,
) -> Result<MemoryImportanceSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut memory = MemoryEvidenceControlClient::new(channel);
    let record = memory
        .override_memory_importance(OverrideMemoryImportanceRequest {
            workspace_id,
            memory_id,
            tag,
            operator_note,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner()
        .record
        .ok_or_else(|| ClientError::RpcFailed {
            code: "MISSING_FIELD".to_owned(),
            message: "missing memory importance record".to_owned(),
        })?;
    Ok(map_memory_importance_snapshot(record))
}
