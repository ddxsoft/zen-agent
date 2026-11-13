//! Session command facade over the existing shared helper implementation.

#[allow(unused_imports)]
pub(crate) use super::{
    run_inspect_session_command, run_inspect_session_json_command, run_interrupt_session_command,
    run_resume_session_command, run_session_skill_attach_command, run_session_skill_detach_command,
    run_session_skill_status_command, run_start_session_command, run_transcript_command,
    run_transcript_json_command, run_watch_events_command,
};

pub(crate) async fn run_workspace_session_command(
    endpoint: &str,
    workspace: &str,
    inputs: Vec<String>,
) -> anyhow::Result<String> {
    anyhow::ensure!(inputs.len() <= 100, "session.too_many_inputs");
    let values = inputs
        .iter()
        .map(|raw| serde_json::from_str::<serde_json::Value>(raw))
        .collect::<Result<Vec<_>, _>>()?;
    let body = serde_json::Value::Array(values);
    anyhow::ensure!(body.to_string().len() <= 8000, "session.inputs_too_large");
    let value = zen_agent_client::workspace::WorkspaceClient::new(endpoint)?
        .create_session(workspace, body)
        .await?;
    Ok(serde_json::to_string_pretty(&value)?)
}

pub(crate) async fn run_workspace_files_command(
    endpoint: &str,
    workspace: &str,
    command: crate::args::WorkspaceFileCommand,
) -> anyhow::Result<String> {
    use crate::args::WorkspaceFileCommand;
    let client = zen_agent_client::workspace::WorkspaceClient::new(endpoint)?;
    let value = match command {
        WorkspaceFileCommand::List => client.list(workspace).await?,
        WorkspaceFileCommand::Upload {
            path,
            logical_path,
            expected_version,
        } => {
            client
                .upload(workspace, &path, &logical_path, expected_version)
                .await?
        }
        WorkspaceFileCommand::Download {
            file_id,
            version,
            destination,
        } => {
            client
                .download_file(workspace, &file_id, version, &destination)
                .await?;
            serde_json::json!({"saved_to":destination})
        }
        WorkspaceFileCommand::DownloadArtifact {
            artifact_id,
            destination,
        } => {
            client.download_artifact(&artifact_id, &destination).await?;
            serde_json::json!({"artifact_id":artifact_id,"saved_to":destination})
        }
    };
    Ok(serde_json::to_string_pretty(&value)?)
}

pub(crate) async fn run_repository_command(
    endpoint: &str,
    workspace: &str,
    command: crate::args::RepositoryCommand,
) -> anyhow::Result<String> {
    use crate::args::RepositoryCommand;
    let client = zen_agent_client::workspace::WorkspaceClient::new(endpoint)?;
    let result=match command {
        RepositoryCommand::Get=>client.repository(workspace).await?,
        RepositoryCommand::Bind{remote_url,credential_id,default_ref,publish_enabled,expected_version}=>client.bind_repository(workspace,serde_json::json!({"remote_url":remote_url,"credential_id":credential_id,"default_ref":default_ref,"publish_enabled":publish_enabled,"expected_version":expected_version})).await?,
        RepositoryCommand::Unbind{expected_version}=>client.unbind_repository(workspace,expected_version).await?,
    };
    Ok(serde_json::to_string_pretty(&result)?)
}
