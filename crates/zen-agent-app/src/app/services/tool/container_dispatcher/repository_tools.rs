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
    ) -> Result<(String, zen_agent_domain::SealedToolBinding)> {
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
        Ok((
            serde_json::json!({"candidate_id": input.candidate_id}).to_string(),
            zen_agent_domain::SealedToolBinding::RepositoryPublish {
                candidate: Box::new(candidate),
            },
        ))
    }

    pub(super) async fn execute_repository_tool(
        &self,
        session: &zen_agent_domain::SessionRecord,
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
        let value = if name == "repository.prepare_publish" {
            let input: Prepare = serde_json::from_str(raw)?;
            let candidate = workspace
                .prepare_repository_publish(actor, &session.session_id, &input.commit_sha)
                .await?;
            serde_json::json!({"candidate_id":candidate.candidate_id,"head_sha":candidate.head_sha,"branch":candidate.branch,"summary":candidate.summary,"expires_at":candidate.expires_at})
        } else {
            let args: Publish = serde_json::from_str(raw)?;
            let candidate: &RepositoryPublishCandidate = match sealed_binding {
                Some(zen_agent_domain::SealedToolBinding::RepositoryPublish { candidate }) => {
                    candidate.as_ref()
                }
                _ => return Err(anyhow!("repository.candidate_not_sealed")),
            };
            anyhow::ensure!(
                args.candidate_id == candidate.candidate_id,
                "repository.candidate_changed"
            );
            serde_json::to_value(
                workspace
                    .publish_approved_repository(actor, &session.session_id, candidate)
                    .await?,
            )?
        };
        Ok(ToolExecutionResult::succeeded(value.to_string()))
    }
}
