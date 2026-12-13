use zen_agent_proto::control::{runtime_control_client::RuntimeControlClient, ListProgramsRequest};

use crate::{ClientError, ProgramListSnapshot};

pub async fn list_programs(endpoint: String) -> Result<ProgramListSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut runtime = RuntimeControlClient::new(channel);
    let reply = runtime
        .list_programs(ListProgramsRequest {})
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(crate::mapping::map_list_programs_response(reply))
}
