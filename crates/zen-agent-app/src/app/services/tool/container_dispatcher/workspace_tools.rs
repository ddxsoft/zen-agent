use super::*;
use zen_agent_domain::{WorkspacePublishInput, WorkspaceSaveInput};

pub(crate) fn is_workspace_tool(name: &str) -> bool {
    matches!(
        name,
        "workspace.deliver_artifact" | "workspace.save_artifact" | "workspace.publish_document"
    )
}

impl ToolService {
    pub(crate) async fn freeze_workspace_approval(
        &self,
        session: &zen_agent_domain::SessionRecord,
        task: &zen_agent_domain::TaskRecord,
        name: &str,
        raw: &str,
        turn: Option<&TurnExecutionContext>,
    ) -> Result<(String, zen_agent_domain::SealedToolBinding)> {
        let actor = turn
            .and_then(TurnExecutionContext::actor)
            .ok_or_else(|| anyhow!("team.execution.denied"))?;
        let workspace = self
            .session_workspace
            .as_ref()
            .ok_or_else(|| anyhow!("session.container_unavailable"))?;
        let (arguments, artifact) = match name {
            "workspace.save_artifact" => {
                let input = workspace
                    .freeze_save_input(
                        actor,
                        &session.session_id,
                        serde_json::from_str::<WorkspaceSaveInput>(raw)?,
                    )
                    .await?;
                let artifact = workspace
                    .artifact_metadata(actor, input.artifact_id.as_deref().unwrap())
                    .await?;
                (serde_json::to_value(input)?, artifact)
            }
            "workspace.publish_document" => {
                let input: WorkspacePublishInput = serde_json::from_str(raw)?;
                zen_agent_adapters::workspace_export::validate_export_path(&format!(
                    "outputs/{}",
                    input.document_path
                ))?;
                workspace
                    .check_project_reader(actor, &input.project_id)
                    .await?;
                let artifact = workspace
                    .artifact_metadata(actor, &input.artifact_id)
                    .await?;
                (serde_json::to_value(input)?, artifact)
            }
            _ => return Err(anyhow!("workspace.unknown_operation")),
        };
        let sealed = zen_agent_domain::SealedToolBinding::WorkspaceArtifact {
            owner_id: actor.user_id().0.to_string(),
            session_id: session.session_id.0.to_string(),
            task_id: task.task_id.0.to_string(),
            tool: name.to_owned(),
            artifact_id: artifact.artifact_id,
            sha256: artifact.sha256,
            size: artifact.size,
        };
        Ok((arguments.to_string(), sealed))
    }

    pub(super) async fn execute_workspace_tool(
        &self,
        session: &zen_agent_domain::SessionRecord,
        task: &zen_agent_domain::TaskRecord,
        name: &str,
        raw: &str,
        sealed_binding: Option<&zen_agent_domain::SealedToolBinding>,
        turn: Option<&TurnExecutionContext>,
    ) -> Result<ToolExecutionResult> {
        let actor = turn
            .and_then(TurnExecutionContext::actor)
            .ok_or_else(|| anyhow!("team.execution.denied"))?;
        let workspace = self
            .session_workspace
            .as_ref()
            .ok_or_else(|| anyhow!("session.container_unavailable"))?;
        let input: serde_json::Value = serde_json::from_str(raw)?;
        if name == "workspace.deliver_artifact" {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Deliver {
                path: String,
            }
            let input: Deliver = serde_json::from_value(input)?;
            let artifact = workspace
                .deliver_artifact(actor, &session.session_id, &input.path)
                .await?;
            return Ok(ToolExecutionResult::succeeded(serde_json::json!({
                "download_url":format!("/api/v1/artifacts/{}/content",artifact.artifact_id),"artifact":artifact,
            }).to_string()));
        }
        let sealed = sealed_binding
            .ok_or_else(|| anyhow!("approval.workspace_binding_required"))?;
        // Recompute the content and identity binding on replay using typed server facts.
        let (current_args, current_sealed) = self
            .freeze_workspace_approval(session, task, name, raw, turn)
            .await?;
        let current_args_val: serde_json::Value = serde_json::from_str(&current_args)?;
        anyhow::ensure!(
            sealed == &current_sealed && input == current_args_val,
            "approval.workspace_binding_changed"
        );
        let value = if name == "workspace.save_artifact" {
            let result = workspace
                .save_artifact(
                    actor,
                    &session.session_id,
                    serde_json::from_value(input.clone())?,
                )
                .await?;
            let url = format!("/api/v1/artifacts/{}/content", result.artifact.artifact_id);
            let mut value = serde_json::to_value(result)?;
            value["download_url"] = url.into();
            value
        } else {
            let input: WorkspacePublishInput = serde_json::from_value(input)?;
            let doc = workspace
                .publish_document(
                    actor,
                    &session.session_id,
                    &input.artifact_id,
                    &input.project_id,
                    &input.document_path,
                    input.expected_version,
                )
                .await?;
            serde_json::json!({"download_url":format!("/api/v1/projects/{}/documents/{}/versions/{}/content",doc.project_id.0,doc.document_id,doc.version),"document":doc})
        };
        Ok(ToolExecutionResult::succeeded(value.to_string()))
    }
}
