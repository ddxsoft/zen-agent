use crate::error::ClientError;
use crate::mapping::map_compatibility_entry_snapshot;
use crate::snapshots::CompatibilityEntrySnapshot;
use zen_agent_proto::control::{
    compatibility_control_client::CompatibilityControlClient, ListCompatibilityRequest,
};

pub async fn list_compatibility(
    endpoint: String,
) -> Result<Vec<CompatibilityEntrySnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut compatibility = CompatibilityControlClient::new(channel);
    let reply = compatibility
        .list_compatibility(ListCompatibilityRequest {})
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply
        .entries
        .into_iter()
        .map(map_compatibility_entry_snapshot)
        .collect())
}
