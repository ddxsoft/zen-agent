use super::*;
use zen_agent_domain::RepositoryPublishCandidate;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Prepare {
    commit_sha: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Publish {
    candidate_id: String,
}

pub(crate) fn is_repository_tool(name: &str) -> bool {
    matches!(
        name,
        "repository.prepare_publish" | "repository.publish_branch"
    )
}

impl ToolService {
    pub(crate) async fn freeze_repository_approval(
        &self,
        session: &zen_agent_domain::SessionRecord,
        raw: &str,
        turn: Option<&TurnExecutionContext>,
    ) -> Result<String> {
        let actor = turn
            .and_then(TurnExecutionContext::actor)
            .ok_or_else(|| anyhow!("team.execution.denied"))?;
        let workspace = self
            .session_workspace
            .as_ref()
            .ok_or_else(|| anyhow!("session.container_unavailable"))?;
        let input: Publish = serde_json::from_str(raw)?;
        let candidate = workspace
            .repository_candidate_for_approval(actor, &session.session_id, &input.candidate_id)
            .await?;
        Ok(serde_json::json!({"__zen_repository_binding":candidate,"arguments":{"candidate_id":input.candidate_id}}).to_string())
    }

    pub(super) async fn execute_repository_tool(
        &self,
        session: &zen_agent_domain::SessionRecord,
        name: &str,
        raw: &str,
        turn: Option<&TurnExecutionContext>,
    ) -> Result<ToolExecutionResult> {
        let actor = turn
            .and_then(TurnExecutionContext::actor)
            .ok_or_else(|| anyhow!("team.execution.denied"))?;
        let workspace = self
            .session_workspace
            .as_ref()
            .ok_or_else(|| anyhow!("session.container_unavailable"))?;
        let value = if name == "repository.prepare_publish" {
            let input: Prepare = serde_json::from_str(raw)?;
            let candidate = workspace
                .prepare_repository_publish(actor, &session.session_id, &input.commit_sha)
                .await?;
            serde_json::json!({"candidate_id":candidate.candidate_id,"head_sha":candidate.head_sha,"branch":candidate.branch,"summary":candidate.summary,"expires_at":candidate.expires_at})
        } else {
            let input: serde_json::Value = serde_json::from_str(raw)?;
            let candidate: RepositoryPublishCandidate = serde_json::from_value(
                input
                    .get("__zen_repository_binding")
                    .cloned()
                    .ok_or_else(|| anyhow!("repository.candidate_not_sealed"))?,
            )?;
            let args: Publish = serde_json::from_value(input["arguments"].clone())?;
            anyhow::ensure!(
                args.candidate_id == candidate.candidate_id,
                "repository.candidate_changed"
            );
            serde_json::to_value(
                workspace
                    .publish_approved_repository(actor, &session.session_id, &candidate)
                    .await?,
            )?
        };
        Ok(ToolExecutionResult::succeeded(value.to_string()))
    }
}
