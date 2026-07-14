use anyhow::{anyhow, Result};
use zen_agent_domain::{
    Channel, ChannelControlDisposition, ChannelControlIntent, ChannelControlOutcome,
    ChannelIdentityBinding, ChannelThreadBinding, ChannelTraceId,
};
use zen_agent_ports::{ChannelPairingStorePort, ChannelStorePort, CredentialPoolPort};

use crate::{
    app::contracts::{ChannelControlSessionPort, ChannelSessionResolver, ChannelTaskReader},
    channel::{
        api::ConfigureChannelImControlsRequest,
        snapshot::{ChannelControlSnapshot, ChannelSnapshot},
    },
};

use crate::app::services::channel::build_channel_snapshot;

pub(crate) async fn configure_channel_im_controls(
    channels: &dyn ChannelStorePort,
    request: ConfigureChannelImControlsRequest,
) -> Result<ChannelSnapshot> {
    let channel = channels
        .get_channel_by_adapter_id(&request.adapter_id)
        .await?
        .ok_or_else(|| anyhow!("channel not found: {}", request.adapter_id))?;
    let channel = channels
        .update_channel_im_controls_enabled(&channel.channel_id, request.enabled)
        .await?
        .ok_or_else(|| anyhow!("channel not found: {}", request.adapter_id))?;
    Ok(build_channel_snapshot(channel))
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn execute_channel_control(
    channels: &dyn ChannelStorePort,
    pairings: &dyn ChannelPairingStorePort,
    credentials: Option<&dyn CredentialPoolPort>,
    sessions: &dyn ChannelSessionResolver,
    tasks: &dyn ChannelTaskReader,
    control_sessions: &dyn ChannelControlSessionPort,
    channel: &Channel,
    identity_binding: Option<&ChannelIdentityBinding>,
    thread_binding: Option<&ChannelThreadBinding>,
    trace_id: Option<ChannelTraceId>,
    adapter_id: &str,
    external_user_id: &str,
    external_thread_id: &str,
    intent: ChannelControlIntent,
) -> Result<ChannelControlSnapshot> {
    let _ = (
        channels,
        pairings,
        credentials,
        sessions,
        tasks,
        control_sessions,
        channel,
        identity_binding,
        thread_binding,
        adapter_id,
        external_user_id,
        external_thread_id,
    );
    let outcome = ChannelControlOutcome::new(
        intent.kind(),
        ChannelControlDisposition::Unavailable,
        "control.unavailable",
        "#zen control: unavailable",
    )?;
    Ok(ChannelControlSnapshot {
        channel_trace_id: trace_id.map(|value| value.0.to_string()),
        command_kind: outcome.command_kind.as_str().to_owned(),
        disposition: outcome.disposition.as_str().to_owned(),
        reason_code: outcome.reason_code,
        response_queue_failed: false,
        egress_event_id: None,
        delivery_attempt_id: None,
    })
}
