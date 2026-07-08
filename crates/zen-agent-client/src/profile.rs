use crate::error::ClientError;
use crate::mapping::{map_profile_explanation_snapshot, map_profile_fact_snapshot};
use crate::snapshots::{ProfileExplanationSnapshot, ProfileFactSnapshot};
use zen_agent_proto::control::{
    profile_control_client::ProfileControlClient, DisableProfileFactRequest,
    ExplainProfileFactRequest, GetProfileFactRequest, ListProfileFactsRequest,
    ResetProfileFactsRequest,
};

pub async fn list_profile_facts(
    endpoint: String,
    state: Option<String>,
    limit: usize,
) -> Result<Vec<ProfileFactSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut profile = ProfileControlClient::new(channel);
    let reply = profile
        .list_profile_facts(ListProfileFactsRequest {
            state: state.unwrap_or_default(),
            limit: limit as u32,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply
        .facts
        .into_iter()
        .map(map_profile_fact_snapshot)
        .collect())
}

pub async fn get_profile_fact(
    endpoint: String,
    profile_fact_id: String,
) -> Result<Option<ProfileFactSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut profile = ProfileControlClient::new(channel);
    let reply = profile
        .get_profile_fact(GetProfileFactRequest { profile_fact_id })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.fact.map(map_profile_fact_snapshot))
}

pub async fn explain_profile_fact(
    endpoint: String,
    profile_fact_id: String,
) -> Result<ProfileExplanationSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut profile = ProfileControlClient::new(channel);
    let reply = profile
        .explain_profile_fact(ExplainProfileFactRequest { profile_fact_id })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(map_profile_explanation_snapshot(reply))
}

pub async fn disable_profile_fact(
    endpoint: String,
    profile_fact_id: String,
    reason: String,
) -> Result<Option<ProfileFactSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut profile = ProfileControlClient::new(channel);
    let reply = profile
        .disable_profile_fact(DisableProfileFactRequest {
            profile_fact_id,
            reason,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.fact.map(map_profile_fact_snapshot))
}

pub async fn reset_profile_facts(endpoint: String) -> Result<u64, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut profile = ProfileControlClient::new(channel);
    let reply = profile
        .reset_profile_facts(ResetProfileFactsRequest {})
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.reset_count)
}
