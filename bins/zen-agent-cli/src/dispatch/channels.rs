use anyhow::Result;

use crate::args::{ChannelCommand, Command};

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
        command => {
            super::legacy_outcome(
                context.client.endpoint().to_owned(),
                Command::Channel { command },
            )
            .await
        }
    }
}

pub(crate) async fn dispatch(context: &CommandContext, command: ChannelCommand) -> Result<()> {
    super::run_cli_command(
        context.client.endpoint().to_owned(),
        Command::Channel { command },
    )
    .await
}
