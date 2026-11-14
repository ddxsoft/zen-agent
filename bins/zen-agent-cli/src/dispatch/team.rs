use super::{CommandContext, CommandResult};
use crate::args::{TeamAuditCommand, TeamCommand, TeamQuotaCommand, TeamQuotaScope};
use crate::args::{TeamProjectCommand, TeamProjectMemberCommand, TeamUserCommand};

pub(crate) async fn dispatch_typed(
    context: &CommandContext,
    command: TeamCommand,
) -> CommandResult {
    if let TeamCommand::User { command } = command {
        return super::rendered_outcome(
            async {
                let (id, enabled) = match command {
                    TeamUserCommand::Enable { user_id } => (user_id, true),
                    TeamUserCommand::Disable { user_id } => (user_id, false),
                };
                let value =
                    zen_agent_client::workspace::WorkspaceClient::new(context.client.endpoint())?
                        .set_team_user_enabled(&id, enabled)
                        .await?;
                Ok(serde_json::to_string_pretty(&value)?)
            }
            .await,
        );
    }
    if let TeamCommand::Project {
        command: TeamProjectCommand::Member { command },
    } = command
    {
        return super::rendered_outcome(
            async {
                let client =
                    zen_agent_client::workspace::WorkspaceClient::new(context.client.endpoint())?;
                let value = match command {
                    TeamProjectMemberCommand::Set {
                        project_id,
                        user_id,
                        role,
                    } => {
                        client
                            .set_team_project_member(&project_id, &user_id, Some(&role))
                            .await?
                    }
                    TeamProjectMemberCommand::Remove {
                        project_id,
                        user_id,
                    } => {
                        client
                            .set_team_project_member(&project_id, &user_id, None)
                            .await?
                    }
                };
                Ok(serde_json::to_string_pretty(&value)?)
            }
            .await,
        );
    }
    if let TeamCommand::Quota { command } = command {
        return super::rendered_outcome(
            async {
                let client =
                    zen_agent_client::workspace::WorkspaceClient::new(context.client.endpoint())?;
                let value = match command {
                    TeamQuotaCommand::Show { scope, id } => {
                        client.team_quotas(scope.resource(), &id).await?
                    }
                    TeamQuotaCommand::Set {
                        scope,
                        id,
                        daily_token_quota,
                        max_concurrent_sessions,
                        max_storage_bytes,
                    } => {
                        anyhow::ensure!(
                            !matches!(scope, TeamQuotaScope::Project)
                                || (daily_token_quota.is_none()
                                    && max_concurrent_sessions.is_none()),
                            "project quota only accepts --max-storage-bytes"
                        );
                        let mut patch = serde_json::Map::new();
                        for (key, value) in [
                            ("daily_token_quota", daily_token_quota),
                            ("max_concurrent_sessions", max_concurrent_sessions),
                            ("max_storage_bytes", max_storage_bytes),
                        ] {
                            if let Some(value) = value {
                                patch.insert(key.into(), value.into());
                            }
                        }
                        anyhow::ensure!(!patch.is_empty(), "supply at least one quota field");
                        client
                            .set_team_quotas(
                                scope.resource(),
                                &id,
                                &serde_json::Value::Object(patch),
                            )
                            .await?
                    }
                };
                Ok(serde_json::to_string_pretty(&value)?)
            }
            .await,
        );
    }
    let TeamCommand::Audit {
        command:
            TeamAuditCommand::Export {
                format,
                output,
                from,
                to,
                project_id,
                session_id,
            },
    } = command
    else {
        unreachable!()
    };
    super::rendered_outcome(
        async {
            let filters = [
                ("from", from),
                ("to", to),
                ("project_id", project_id),
                ("session_id", session_id),
            ];
            let query = filters
                .iter()
                .filter_map(|(key, value)| value.as_deref().map(|v| (*key, v)))
                .collect::<Vec<_>>();
            zen_agent_client::workspace::WorkspaceClient::new(context.client.endpoint())?
                .export_team_audit(&format, &query, &output)
                .await?;
            Ok(format!("audit exported: {}", output.display()))
        }
        .await,
    )
}
