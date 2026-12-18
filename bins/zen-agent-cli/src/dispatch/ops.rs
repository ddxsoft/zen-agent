use anyhow::Result;

use crate::args::{OpsCommand, OpsExecpolicyCommand, OpsMetricsCommand};

use super::{CommandContext, CommandResult, DispatchRoute};

pub(crate) fn route(command: &OpsCommand) -> DispatchRoute {
    let action = match command {
        OpsCommand::Status { .. } => "status",
        OpsCommand::Doctor { .. } => "doctor",
        OpsCommand::Compatibility => "compatibility",
        OpsCommand::CompatBundle { .. } => "compat_bundle",
        OpsCommand::Readiness { .. } => "readiness",
        OpsCommand::Diagnostics { .. } => "diagnostics",
        OpsCommand::Approval { .. } => "approval",
        OpsCommand::WebResultCache { .. } => "web-result-cache",
        OpsCommand::Stewardship { .. } => "stewardship",
        OpsCommand::MemoryEvidence { .. } => "memory-evidence",
        OpsCommand::Memory { .. } => "memory",
        OpsCommand::Metrics { .. } => "metrics",
        OpsCommand::Execpolicy { .. } => "execpolicy",
    };
    DispatchRoute::new("ops", action)
}

pub(crate) async fn dispatch_typed(context: &CommandContext, command: OpsCommand) -> CommandResult {
    match command {
        OpsCommand::Status { .. } => {
            let snapshot =
                crate::client::fetch_status_snapshot(context.client.endpoint().to_owned())
                    .await
                    .map_err(|error| crate::output::CliError::from_client(&error))?;
            let mut session = zen_agent_presentation::ProjectionSession::new("cli:status");
            let document =
                zen_agent_presentation::project_control_plane_status(&snapshot, &mut session);
            let rendered = crate::output::presentation::format_control_plane_status(&document)
                .map_err(|message| {
                    crate::output::CliError::protocol("PRESENTATION_ERROR", message)
                })?;
            let data = crate::output::status_json_value(snapshot);
            Ok(super::CommandOutcome::success(super::CommandPayload::text(
                data, rendered,
            )))
        }
        OpsCommand::Doctor { .. } => {
            unreachable!("canonical doctor is handled before endpoint resolution")
        }
        OpsCommand::Compatibility => super::rendered_outcome(
            crate::run_compatibility_command(context.client.endpoint().to_owned()).await,
        ),
        OpsCommand::CompatBundle {
            program,
            skill,
            json,
        } => {
            let report = crate::compat_bundle::collect_compat_bundle(
                context.client.endpoint().to_owned(),
                program.as_deref(),
                skill.as_deref(),
            )
            .await
            .map_err(super::map_anyhow_error)?;
            let human = crate::compat_bundle::render_compat_bundle_human(&report);
            let legacy = if json {
                Some(
                    crate::compat_bundle::render_compat_bundle_json(&report)
                        .map_err(super::map_anyhow_error)?,
                )
            } else {
                None
            };
            super::snapshot_outcome(&report, human, legacy)
        }
        OpsCommand::Readiness {
            session_id,
            prompt_text,
            skill_names,
            shell_command,
            path,
            json,
        } => super::rendered_outcome(
            crate::run_readiness_command(
                context.client.endpoint().to_owned(),
                crate::client::ReadinessCommand {
                    session_id,
                    prompt_text,
                    skill_names,
                    shell_command,
                    path,
                },
                json,
            )
            .await,
        ),
        OpsCommand::Approval { command } => super::approval::dispatch_typed(context, command).await,
        OpsCommand::WebResultCache { session_id, clear } => {
            let reply =
                zen_agent_client::manage_web_result_cache(&context.client, session_id, clear)
                    .await
                    .map_err(|error| crate::output::CliError::from_client(&error))?;
            let data = serde_json::json!(&reply);
            let rendered = match reply.removed_entries {
                Some(removed) => format!(
                    "Web result cache for {}\nRemoved {removed} entries",
                    reply.workspace_id
                ),
                None => format!(
                    "Web result cache for {}\n{} entries, {} bytes",
                    reply.workspace_id, reply.entries, reply.bytes
                ),
            };
            Ok(super::CommandOutcome::success(super::CommandPayload::text(
                data, rendered,
            )))
        }
        OpsCommand::Diagnostics { command } => {
            super::diagnostics::dispatch_typed(context, command).await
        }
        OpsCommand::Stewardship { command } => {
            super::stewardship::dispatch_typed(context, command).await
        }
        OpsCommand::MemoryEvidence {
            workspace_id,
            goal_id,
            session_id,
            scope,
            limit,
        } => {
            super::memory::evidence(context, workspace_id, goal_id, session_id, scope, limit).await
        }
        OpsCommand::Memory { command } => super::memory::dispatch_typed(context, command).await,
        OpsCommand::Metrics { command } => match command {
            OpsMetricsCommand::Export {
                workspace,
                session,
                intent,
                since,
                until,
                json,
            } => {
                let report = zen_agent_client::export_ops_metrics(
                    context.client.endpoint().to_owned(),
                    zen_agent_client::OpsMetricsFilter {
                        workspace_id: workspace,
                        session_id: session,
                        intent_id: intent,
                        since,
                        until,
                    },
                )
                .await
                .map_err(|error| crate::output::CliError::from_client(&error))?;
                let human = crate::output::format_ops_metrics(&report);
                let legacy = if json {
                    Some(
                        crate::output::format_ops_metrics_json(&report)
                            .map_err(super::map_anyhow_error)?,
                    )
                } else {
                    None
                };
                super::snapshot_outcome(&report, human, legacy)
            }
        },
        OpsCommand::Execpolicy { command } => match command {
            OpsExecpolicyCommand::Inspect { json } => {
                let profile_dir = context
                    .profile_dir
                    .clone()
                    .unwrap_or_else(crate::config::default_profile_dir);
                let loaded = zen_agent_adapters::load_execpolicy(&profile_dir);
                let data = crate::output::execpolicy_inspect_json_value(&loaded);
                let human = crate::output::format_execpolicy_inspect(&loaded);
                let legacy = if json {
                    Some(
                        crate::output::format_execpolicy_inspect_json(&loaded)
                            .map_err(super::map_anyhow_error)?,
                    )
                } else {
                    None
                };
                super::snapshot_outcome(&data, human, legacy)
            }
        },
    }
}

pub(crate) async fn dispatch(context: &CommandContext, command: OpsCommand) -> Result<()> {
    debug_assert!(!matches!(command, OpsCommand::Doctor { .. }));
    dispatch_typed(context, command)
        .await
        .map(|_| ())
        .map_err(anyhow::Error::new)
}
