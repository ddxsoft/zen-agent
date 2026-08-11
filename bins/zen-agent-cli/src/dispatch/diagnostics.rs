use crate::args::{CanaryPromotionCommand, DiagnosticsCommand};

use super::{CommandContext, CommandResult};

pub(crate) async fn dispatch_typed(
    context: &CommandContext,
    command: DiagnosticsCommand,
) -> CommandResult {
    let endpoint = context.client.endpoint().to_owned();
    let result = match command {
        DiagnosticsCommand::Aggregate {
            session_id,
            goal_id,
            channel_adapter_id,
            limit,
        } => {
            crate::run_aggregated_diagnostics_command(
                endpoint,
                session_id,
                goal_id,
                channel_adapter_id,
                limit,
            )
            .await
        }
        DiagnosticsCommand::ReductionMetrics {
            workspace_id,
            window_start_unix_secs,
            window_end_unix_secs,
        } => {
            crate::run_reduction_metrics_command(
                endpoint,
                workspace_id,
                window_start_unix_secs,
                window_end_unix_secs,
            )
            .await
        }
        DiagnosticsCommand::CanaryPromotion { command } => match command {
            CanaryPromotionCommand::Record {
                workspace_id,
                baseline_policy_digest,
                canary_policy_digest,
                baseline_policy_source,
                canary_policy_source,
                provider,
                model,
                effective_max_context_units,
                invocation_kind,
                sample_schema_revision,
                baseline_window_start_unix_secs,
                baseline_window_end_unix_secs,
                canary_window_start_unix_secs,
                canary_window_end_unix_secs,
                rollback_owner,
                operator_note,
                intent,
            } => {
                let baseline_key = crate::client::ReductionMetricsRollupKeySnapshot {
                    workspace_id: workspace_id.clone(),
                    policy_digest: baseline_policy_digest,
                    policy_source: baseline_policy_source,
                    provider: provider.clone(),
                    model: model.clone(),
                    effective_max_context_units,
                    invocation_kind: invocation_kind.clone(),
                    sample_schema_revision,
                };
                let canary_key = crate::client::ReductionMetricsRollupKeySnapshot {
                    workspace_id: workspace_id.clone(),
                    policy_digest: canary_policy_digest,
                    policy_source: canary_policy_source,
                    provider,
                    model,
                    effective_max_context_units,
                    invocation_kind,
                    sample_schema_revision,
                };
                crate::run_canary_promotion_record_command(
                    endpoint,
                    crate::client::RecordCanaryPromotionAssessmentInput {
                        workspace_id,
                        baseline_key,
                        canary_key,
                        baseline_window_start_unix_secs,
                        baseline_window_end_unix_secs,
                        canary_window_start_unix_secs,
                        canary_window_end_unix_secs,
                        rollback_owner,
                        operator_note,
                        intent,
                    },
                )
                .await
            }
            CanaryPromotionCommand::Get { record_id } => {
                crate::run_canary_promotion_get_command(endpoint, record_id).await
            }
            CanaryPromotionCommand::List {
                workspace_id,
                limit,
            } => crate::run_canary_promotion_list_command(endpoint, workspace_id, limit).await,
        },
    };
    super::rendered_outcome(result)
}
