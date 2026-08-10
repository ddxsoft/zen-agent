use anyhow::Result;

use crate::args::{ChannelCommand, Command};

use super::{CommandContext, DispatchRoute};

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

pub(crate) async fn dispatch(context: &CommandContext, command: ChannelCommand) -> Result<()> {
    super::run_cli_command(
        context.client.endpoint().to_owned(),
        Command::Channel { command },
    )
    .await
}
