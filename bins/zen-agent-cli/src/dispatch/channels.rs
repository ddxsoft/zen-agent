use anyhow::Result;

use crate::args::{ChannelCommand, ChannelResetCommand};

use super::{CommandContext, CommandOutcome, CommandPayload, CommandResult, DispatchRoute};

pub(crate) fn route(command: &ChannelCommand) -> DispatchRoute {
    let action = match command {
        ChannelCommand::List => "list",
        ChannelCommand::Enable { .. } => "enable",
        ChannelCommand::Disable { .. } => "disable",
        ChannelCommand::Test { .. } => "test",
        ChannelCommand::TransportTest { .. } => "transport-test",
        ChannelCommand::FeishuCheck { .. } => "feishu-check",
        ChannelCommand::TransportPoll { .. } => "transport-poll",
        ChannelCommand::Submit { .. } => "submit",
        ChannelCommand::Bindings { .. } => "bindings",
        ChannelCommand::Approve { .. } => "approve",
        ChannelCommand::Reject { .. } => "reject",
        ChannelCommand::Reset { .. } => "reset",
        ChannelCommand::Rebind { .. } => "rebind",
        ChannelCommand::Decisions { .. } => "decisions",
        ChannelCommand::IngressDiagnostics { .. } => "ingress-diagnostics",
        ChannelCommand::Threads { .. } => "threads",
        ChannelCommand::Delivery { .. } => "delivery",
        ChannelCommand::DeliveryTick { .. } => "delivery-tick",
        ChannelCommand::TransportDeliveryTick { .. } => "transport-delivery-tick",
        ChannelCommand::PairingList { .. } => "pairing-list",
        ChannelCommand::PairingSubmit { .. } => "pairing-submit",
        ChannelCommand::BindingStatus { .. } => "binding-status",
        ChannelCommand::TraceInspect { .. } => "trace-inspect",
        ChannelCommand::TraceList { .. } => "trace-list",
        ChannelCommand::GatewaySend { .. } => "gateway-send",
    };
    DispatchRoute::new("channel", action)
}

pub(crate) async fn dispatch_typed(
    context: &CommandContext,
    command: ChannelCommand,
) -> CommandResult {
    match command {
        ChannelCommand::List => {
            let channels = crate::client::list_channels(context.client.endpoint().to_owned())
                .await
                .map_err(|error| crate::output::CliError::from_client(&error))?;
            let rendered = crate::format_channels(&channels);
            let data = serde_json::json!({
                "channels": channels.iter().map(|channel| serde_json::json!({
                    "adapter_id": channel.adapter_id,
                    "kind": channel.kind,
                    "state": channel.state,
                    "risk_class": channel.risk_class,
                    "capabilities": channel.capabilities,
                    "governance_decision": channel.governance_decision,
                    "governance_reason_code": channel.governance_reason_code,
                })).collect::<Vec<_>>()
            });
            Ok(CommandOutcome::success(CommandPayload::text(
                data, rendered,
            )))
        }
        command => dispatch_action(context.client.endpoint().to_owned(), command).await,
    }
}

pub(crate) async fn dispatch(context: &CommandContext, command: ChannelCommand) -> Result<()> {
    dispatch_typed(context, command)
        .await
        .map(|_| ())
        .map_err(anyhow::Error::new)
}

async fn dispatch_action(endpoint: String, command: ChannelCommand) -> CommandResult {
    let result = match command {
        ChannelCommand::List => unreachable!("list handled by typed dispatcher"),
        ChannelCommand::Enable { adapter_id } => {
            crate::run_channel_set_enabled_command(endpoint, adapter_id, true).await
        }
        ChannelCommand::Disable { adapter_id } => {
            crate::run_channel_set_enabled_command(endpoint, adapter_id, false).await
        }
        ChannelCommand::Test { adapter_id } => {
            crate::run_channel_test_command(endpoint, adapter_id).await
        }
        ChannelCommand::TransportTest { adapter_id } => {
            crate::run_channel_transport_test_command(endpoint, adapter_id).await
        }
        ChannelCommand::FeishuCheck { adapter_id } => {
            crate::run_feishu_check_command(endpoint, adapter_id).await
        }
        ChannelCommand::TransportPoll {
            adapter_id,
            cursor,
            limit,
        } => crate::run_channel_transport_poll_command(endpoint, adapter_id, cursor, limit).await,
        ChannelCommand::Submit {
            adapter_id,
            external_message_id,
            external_thread_id,
            external_user_id,
            text,
        } => {
            crate::run_channel_submit_command(
                endpoint,
                adapter_id,
                external_message_id,
                external_thread_id,
                external_user_id,
                text,
            )
            .await
        }
        ChannelCommand::Bindings { adapter_id } => {
            crate::run_channel_bindings_command(endpoint, adapter_id).await
        }
        ChannelCommand::Approve {
            adapter_id,
            external_user_id,
            external_thread_id,
            workspace_id,
            session_id,
            reason,
            operator,
        } => {
            crate::run_channel_approve_command(
                endpoint,
                adapter_id,
                external_user_id,
                external_thread_id,
                workspace_id,
                session_id,
                reason,
                operator,
            )
            .await
        }
        ChannelCommand::Reject {
            adapter_id,
            external_user_id,
            external_thread_id,
            workspace_id,
            reason,
            operator,
        } => {
            crate::run_channel_reject_command(
                endpoint,
                adapter_id,
                external_user_id,
                external_thread_id,
                workspace_id,
                reason,
                operator,
            )
            .await
        }
        ChannelCommand::Reset { command } => match command {
            ChannelResetCommand::Identity {
                binding_id,
                reason,
                operator,
            } => {
                crate::run_channel_reset_command(
                    endpoint,
                    "identity".to_owned(),
                    binding_id,
                    reason,
                    operator,
                )
                .await
            }
            ChannelResetCommand::Thread {
                binding_id,
                reason,
                operator,
            } => {
                crate::run_channel_reset_command(
                    endpoint,
                    "thread".to_owned(),
                    binding_id,
                    reason,
                    operator,
                )
                .await
            }
        },
        ChannelCommand::Rebind {
            thread_binding_id,
            session_id,
            workspace_id,
            reason,
            operator,
        } => {
            crate::run_channel_rebind_command(
                endpoint,
                thread_binding_id,
                session_id,
                workspace_id,
                reason,
                operator,
            )
            .await
        }
        ChannelCommand::Decisions { adapter_id, limit } => {
            crate::run_channel_decisions_command(endpoint, adapter_id, limit).await
        }
        ChannelCommand::IngressDiagnostics { adapter_id, limit } => {
            crate::run_channel_ingress_diagnostics_command(endpoint, adapter_id, limit).await
        }
        ChannelCommand::Threads { adapter_id } => {
            crate::run_channel_threads_command(endpoint, adapter_id).await
        }
        ChannelCommand::Delivery { limit } => {
            crate::run_channel_delivery_command(endpoint, limit).await
        }
        ChannelCommand::DeliveryTick { limit } => {
            crate::run_channel_delivery_tick_command(endpoint, limit).await
        }
        ChannelCommand::TransportDeliveryTick { adapter_id, limit } => {
            crate::run_channel_transport_delivery_tick_command(endpoint, adapter_id, limit).await
        }
        ChannelCommand::PairingList { adapter_id, limit } => {
            crate::run_channel_pairing_list_command(endpoint, adapter_id, limit).await
        }
        ChannelCommand::PairingSubmit {
            adapter_id,
            external_user_id,
            external_thread_id,
            code,
            action,
        } => {
            crate::run_channel_pairing_submit_command(
                endpoint,
                adapter_id,
                external_user_id,
                external_thread_id,
                code,
                action,
            )
            .await
        }
        ChannelCommand::BindingStatus {
            adapter_id,
            external_user_id,
            external_thread_id,
        } => {
            crate::run_channel_binding_status_command(
                endpoint,
                adapter_id,
                external_user_id,
                external_thread_id,
            )
            .await
        }
        ChannelCommand::TraceInspect { channel_trace_id } => {
            crate::run_channel_trace_inspect_command(endpoint, channel_trace_id).await
        }
        ChannelCommand::TraceList { limit } => {
            crate::run_channel_trace_list_command(endpoint, limit).await
        }
        ChannelCommand::GatewaySend {
            gateway_name,
            external_thread_id,
            prompt_text,
            skill_names,
        } => {
            crate::run_gateway_send_command(
                endpoint,
                gateway_name,
                external_thread_id,
                prompt_text,
                skill_names,
            )
            .await
        }
    };
    super::rendered_outcome(result)
}
