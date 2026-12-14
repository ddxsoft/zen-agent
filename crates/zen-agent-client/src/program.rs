use zen_agent_proto::control::{
    runtime_control_client::RuntimeControlClient, ListProgramRunsRequest, ListProgramsRequest,
};

use crate::{ClientError, ProgramListSnapshot, ProgramRunListQuery, ProgramRunListSnapshot};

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

pub async fn list_program_runs(
    endpoint: String,
    query: ProgramRunListQuery,
) -> Result<ProgramRunListSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut runtime = RuntimeControlClient::new(channel);
    let reply = runtime
        .list_program_runs(ListProgramRunsRequest {
            workspace_id: query.workspace_id,
            session_id: query.session_id,
            program_id: query.program_id,
            intent_id: query.intent_id,
            limit: query.limit,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(crate::mapping::map_list_program_runs_response(reply))
}
