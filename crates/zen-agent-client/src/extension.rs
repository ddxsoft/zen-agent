use crate::error::ClientError;
use crate::snapshots::{
    ExtensionsCatalogSnapshot, GatewayPromptSnapshot, GatewaySnapshot, PluginSnapshot,
    SkillSnapshot,
};
use zen_agent_proto::control::{
    extension_control_client::ExtensionControlClient, ListExtensionsRequest,
    SubmitGatewayPromptRequest,
};

pub async fn list_extensions(endpoint: String) -> Result<ExtensionsCatalogSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut extensions = ExtensionControlClient::new(channel);
    let reply = extensions
        .list_extensions(ListExtensionsRequest {})
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();

    Ok(ExtensionsCatalogSnapshot {
        gateways: reply
            .gateways
            .into_iter()
            .map(|gateway| GatewaySnapshot {
                name: gateway.name,
                description: gateway.description,
            })
            .collect(),
        plugins: reply
            .plugins
            .into_iter()
            .map(|plugin| PluginSnapshot {
                name: plugin.name,
                description: plugin.description,
                allowed_rpcs: plugin.allowed_rpcs,
            })
            .collect(),
        skills: reply
            .skills
            .into_iter()
            .map(|skill| SkillSnapshot {
                name: skill.name,
                description: skill.description,
                context_titles: skill.context_titles,
                source: skill.source,
                format: skill.format,
                scan_verdict: skill.scan_verdict,
                is_attachable: skill.is_attachable,
                linked_file_count: skill.linked_file_count,
                required_environment_variables: skill.required_environment_variables,
                required_config_keys: skill.required_config_keys,
            })
            .collect(),
    })
}

pub async fn submit_gateway_prompt(
    endpoint: String,
    gateway_name: String,
    external_thread_id: String,
    prompt_text: String,
    skill_names: Vec<String>,
) -> Result<GatewayPromptSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut extensions = ExtensionControlClient::new(channel);
    let reply = extensions
        .submit_gateway_prompt(SubmitGatewayPromptRequest {
            gateway_name,
            external_thread_id,
            prompt_text,
            skill_names,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();

    Ok(GatewayPromptSnapshot {
        session_id: reply.session_id,
        task_id: reply.task_id,
        task_lifecycle_state: reply.task_lifecycle_state,
        created_session: reply.created_session,
        applied_skills: reply.applied_skills,
    })
}
