use crate::error::ClientError;
use crate::mapping::{
    map_channel_binding_decision_snapshot, map_channel_delivery_attempt_snapshot,
    map_channel_delivery_tick_snapshot, map_channel_delivery_worker_status_snapshot,
    map_channel_identity_binding_snapshot, map_channel_ingress_diagnostic_snapshot,
    map_channel_pairing_challenge_snapshot, map_channel_snapshot,
    map_channel_thread_binding_snapshot, map_channel_trace_list_item_snapshot,
    map_channel_trace_snapshot, map_channel_transport_delivery_tick_snapshot,
    map_channel_transport_poll_snapshot, map_channel_transport_test_snapshot,
};
use crate::snapshots::{
    ChannelBindingDecisionSnapshot, ChannelBindingResetSnapshot, ChannelBindingStatusSnapshot,
    ChannelBindingsSnapshot, ChannelDeliveryAttemptSnapshot, ChannelDeliveryTickSnapshot,
    ChannelDeliveryWorkerStatusSnapshot, ChannelIngressDiagnosticSnapshot,
    ChannelIngressSubmitSnapshot, ChannelPairingChallengeSnapshot, ChannelSnapshot,
    ChannelTestResultSnapshot, ChannelThreadBindingSnapshot, ChannelTraceListItemSnapshot,
    ChannelTraceSnapshot, ChannelTransportPollSnapshot, ChannelTransportTestResultSnapshot,
    FeishuCheckSnapshot,
};
use zen_agent_proto::control::{
    channel_control_client::ChannelControlClient, ApproveChannelBindingRequest,
    GetChannelBindingStatusRequest, GetChannelDeliveryWorkerStatusRequest,
    InspectChannelTraceRequest, ListChannelBindingDecisionsRequest, ListChannelBindingsRequest,
    ListChannelDeliveryAttemptsRequest, ListChannelIngressDiagnosticsRequest,
    ListChannelPairingChallengesRequest, ListChannelThreadBindingsRequest,
    ListChannelTracesRequest, ListChannelsRequest, PollChannelTransportRequest,
    RebindChannelThreadRequest, RejectChannelBindingRequest, ResetChannelBindingRequest,
    RunFeishuTransportCheckRequest, SetChannelEnabledRequest, SubmitChannelIngressRequest,
    SubmitPairingCodeRequest, TestChannelRequest, TestChannelTransportRequest,
    TickChannelDeliveryRequest, TickChannelTransportDeliveryRequest,
};

pub async fn submit_pairing_code(
    endpoint: String,
    adapter_id: String,
    external_user_id: String,
    external_thread_id: String,
    code: String,
    action: String,
) -> Result<ChannelPairingChallengeSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut client = ChannelControlClient::new(channel);
    let reply = client
        .submit_pairing_code(SubmitPairingCodeRequest {
            adapter_id,
            external_user_id,
            external_thread_id,
            code,
            action,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    reply
        .snapshot
        .map(map_channel_pairing_challenge_snapshot)
        .ok_or_else(|| ClientError::RpcFailed {
            code: "MISSING_FIELD".to_owned(),
            message: "channel pairing snapshot missing".to_owned(),
        })
}

pub async fn list_channel_pairing_challenges(
    endpoint: String,
    adapter_id: Option<String>,
    limit: usize,
) -> Result<Vec<ChannelPairingChallengeSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut client = ChannelControlClient::new(channel);
    let reply = client
        .list_channel_pairing_challenges(ListChannelPairingChallengesRequest {
            adapter_id: adapter_id.unwrap_or_default(),
            limit: limit.clamp(1, 100) as u32,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply
        .challenges
        .into_iter()
        .map(map_channel_pairing_challenge_snapshot)
        .collect())
}

pub async fn get_channel_binding_status(
    endpoint: String,
    adapter_id: String,
    external_user_id: String,
    external_thread_id: String,
) -> Result<ChannelBindingStatusSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut client = ChannelControlClient::new(channel);
    let reply = client
        .get_channel_binding_status(GetChannelBindingStatusRequest {
            adapter_id,
            external_user_id,
            external_thread_id,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(ChannelBindingStatusSnapshot {
        identity_binding: reply
            .identity_binding
            .map(map_channel_identity_binding_snapshot),
        thread_binding: reply
            .thread_binding
            .map(map_channel_thread_binding_snapshot),
        latest_decision: reply
            .latest_decision
            .map(map_channel_binding_decision_snapshot),
    })
}

pub async fn inspect_channel_trace(
    endpoint: String,
    channel_trace_id: String,
) -> Result<ChannelTraceSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut client = ChannelControlClient::new(channel);
    let reply = client
        .inspect_channel_trace(InspectChannelTraceRequest { channel_trace_id })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    reply
        .snapshot
        .map(map_channel_trace_snapshot)
        .ok_or_else(|| ClientError::RpcFailed {
            code: "MISSING_FIELD".to_owned(),
            message: "channel trace snapshot missing".to_owned(),
        })
}

pub async fn list_channel_traces(
    endpoint: String,
    limit: usize,
) -> Result<Vec<ChannelTraceListItemSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut client = ChannelControlClient::new(channel);
    let reply = client
        .list_channel_traces(ListChannelTracesRequest {
            limit: limit.clamp(1, 100) as u32,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply
        .traces
        .into_iter()
        .map(map_channel_trace_list_item_snapshot)
        .collect())
}
pub async fn list_channels(endpoint: String) -> Result<Vec<ChannelSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut channels = ChannelControlClient::new(channel);
    let reply = channels
        .list_channels(ListChannelsRequest {})
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply
        .channels
        .into_iter()
        .map(map_channel_snapshot)
        .collect())
}

pub async fn set_channel_enabled(
    endpoint: String,
    adapter_id: String,
    enabled: bool,
) -> Result<Option<ChannelSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut channels = ChannelControlClient::new(channel);
    let reply = channels
        .set_channel_enabled(SetChannelEnabledRequest {
            adapter_id,
            enabled,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.channel.map(map_channel_snapshot))
}

pub async fn test_channel(
    endpoint: String,
    adapter_id: String,
) -> Result<ChannelTestResultSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut channels = ChannelControlClient::new(channel);
    let reply = channels
        .test_channel(TestChannelRequest { adapter_id })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(ChannelTestResultSnapshot {
        adapter_id: reply.adapter_id,
        status: reply.status,
        details: reply.details,
    })
}

pub async fn test_channel_transport(
    endpoint: String,
    adapter_id: String,
) -> Result<ChannelTransportTestResultSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut channels = ChannelControlClient::new(channel);
    let reply = channels
        .test_channel_transport(TestChannelTransportRequest { adapter_id })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(map_channel_transport_test_snapshot(reply))
}

pub async fn poll_channel_transport(
    endpoint: String,
    adapter_id: String,
    cursor: Option<String>,
    limit: usize,
) -> Result<ChannelTransportPollSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut channels = ChannelControlClient::new(channel);
    let reply = channels
        .poll_channel_transport(PollChannelTransportRequest {
            adapter_id,
            cursor: cursor.unwrap_or_default(),
            limit: limit as u32,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(map_channel_transport_poll_snapshot(reply))
}

pub async fn submit_channel_ingress(
    endpoint: String,
    adapter_id: String,
    external_message_id: String,
    external_thread_id: String,
    external_user_id: String,
    text: String,
) -> Result<ChannelIngressSubmitSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut channels = ChannelControlClient::new(channel);
    let reply = channels
        .submit_channel_ingress(SubmitChannelIngressRequest {
            adapter_id,
            external_message_id,
            external_thread_id,
            external_user_id,
            text,
            attachments_json: "[]".to_owned(),
            skill_names: vec![],
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(ChannelIngressSubmitSnapshot {
        session_id: reply.session_id,
        task_id: reply.task_id,
        task_lifecycle_state: reply.task_lifecycle_state,
        created_session: reply.created_session,
        duplicate_ingress: reply.duplicate_ingress,
        binding_state: reply.binding_state,
        binding_decision_id: reply.binding_decision_id,
        ingress_diagnostic_id: reply.ingress_diagnostic_id,
        duplicate_reason: reply.duplicate_reason,
    })
}

pub async fn list_channel_bindings(
    endpoint: String,
    adapter_id: Option<String>,
) -> Result<ChannelBindingsSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut channels = ChannelControlClient::new(channel);
    let reply = channels
        .list_channel_bindings(ListChannelBindingsRequest {
            adapter_id: adapter_id.unwrap_or_default(),
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(ChannelBindingsSnapshot {
        identity_bindings: reply
            .identity_bindings
            .into_iter()
            .map(map_channel_identity_binding_snapshot)
            .collect(),
        thread_bindings: reply
            .thread_bindings
            .into_iter()
            .map(map_channel_thread_binding_snapshot)
            .collect(),
    })
}

#[allow(clippy::too_many_arguments)] // Public RPC helper mirrors the wire request fields.
pub async fn approve_channel_binding(
    endpoint: String,
    adapter_id: String,
    external_user_id: String,
    external_thread_id: String,
    workspace_id: String,
    session_id: Option<String>,
    reason: String,
    operator_id: String,
) -> Result<Option<ChannelBindingDecisionSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut channels = ChannelControlClient::new(channel);
    let reply = channels
        .approve_channel_binding(ApproveChannelBindingRequest {
            adapter_id,
            external_user_id,
            external_thread_id,
            workspace_id,
            session_id: session_id.unwrap_or_default(),
            reason,
            operator_id,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.decision.map(map_channel_binding_decision_snapshot))
}

pub async fn reject_channel_binding(
    endpoint: String,
    adapter_id: String,
    external_user_id: String,
    external_thread_id: String,
    workspace_id: String,
    reason: String,
    operator_id: String,
) -> Result<Option<ChannelBindingDecisionSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut channels = ChannelControlClient::new(channel);
    let reply = channels
        .reject_channel_binding(RejectChannelBindingRequest {
            adapter_id,
            external_user_id,
            external_thread_id,
            workspace_id,
            reason,
            operator_id,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply.decision.map(map_channel_binding_decision_snapshot))
}

pub async fn reset_channel_binding(
    endpoint: String,
    binding_kind: String,
    binding_id: String,
    reason: String,
    operator_id: String,
) -> Result<ChannelBindingResetSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut channels = ChannelControlClient::new(channel);
    let reply = channels
        .reset_channel_binding(ResetChannelBindingRequest {
            binding_kind,
            binding_id,
            reason,
            operator_id,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(ChannelBindingResetSnapshot {
        identity_binding: reply
            .identity_binding
            .map(map_channel_identity_binding_snapshot),
        thread_binding: reply
            .thread_binding
            .map(map_channel_thread_binding_snapshot),
    })
}

pub async fn rebind_channel_thread(
    endpoint: String,
    thread_binding_id: String,
    session_id: String,
    workspace_id: String,
    reason: String,
    operator_id: String,
) -> Result<Option<ChannelThreadBindingSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut channels = ChannelControlClient::new(channel);
    let reply = channels
        .rebind_channel_thread(RebindChannelThreadRequest {
            thread_binding_id,
            session_id,
            workspace_id,
            reason,
            operator_id,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply
        .thread_binding
        .map(map_channel_thread_binding_snapshot))
}

pub async fn list_channel_binding_decisions(
    endpoint: String,
    adapter_id: Option<String>,
    limit: usize,
) -> Result<Vec<ChannelBindingDecisionSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut channels = ChannelControlClient::new(channel);
    let reply = channels
        .list_channel_binding_decisions(ListChannelBindingDecisionsRequest {
            adapter_id: adapter_id.unwrap_or_default(),
            limit: limit as u32,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply
        .decisions
        .into_iter()
        .map(map_channel_binding_decision_snapshot)
        .collect())
}

pub async fn list_channel_ingress_diagnostics(
    endpoint: String,
    adapter_id: Option<String>,
    limit: usize,
) -> Result<Vec<ChannelIngressDiagnosticSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut channels = ChannelControlClient::new(channel);
    let reply = channels
        .list_channel_ingress_diagnostics(ListChannelIngressDiagnosticsRequest {
            adapter_id: adapter_id.unwrap_or_default(),
            limit: limit as u32,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply
        .diagnostics
        .into_iter()
        .map(map_channel_ingress_diagnostic_snapshot)
        .collect())
}

pub async fn list_channel_thread_bindings(
    endpoint: String,
    adapter_id: Option<String>,
) -> Result<Vec<ChannelThreadBindingSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut channels = ChannelControlClient::new(channel);
    let reply = channels
        .list_channel_thread_bindings(ListChannelThreadBindingsRequest {
            adapter_id: adapter_id.unwrap_or_default(),
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply
        .bindings
        .into_iter()
        .map(map_channel_thread_binding_snapshot)
        .collect())
}

pub async fn list_channel_delivery_attempts(
    endpoint: String,
    limit: usize,
) -> Result<Vec<ChannelDeliveryAttemptSnapshot>, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut channels = ChannelControlClient::new(channel);
    let reply = channels
        .list_channel_delivery_attempts(ListChannelDeliveryAttemptsRequest {
            limit: limit as u32,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(reply
        .attempts
        .into_iter()
        .map(map_channel_delivery_attempt_snapshot)
        .collect())
}

pub async fn fetch_channel_delivery_worker_status(
    endpoint: String,
) -> Result<ChannelDeliveryWorkerStatusSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut channels = ChannelControlClient::new(channel);
    let reply = channels
        .get_channel_delivery_worker_status(GetChannelDeliveryWorkerStatusRequest {})
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    let status = reply.status.ok_or_else(|| ClientError::RpcFailed {
        code: "MISSING_FIELD".to_owned(),
        message: "channel delivery worker status missing".to_owned(),
    })?;
    Ok(map_channel_delivery_worker_status_snapshot(status))
}

pub async fn tick_channel_delivery(
    endpoint: String,
    limit: usize,
) -> Result<ChannelDeliveryTickSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut channels = ChannelControlClient::new(channel);
    let reply = channels
        .tick_channel_delivery(TickChannelDeliveryRequest {
            limit: limit as u32,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(map_channel_delivery_tick_snapshot(reply))
}

pub async fn tick_channel_transport_delivery(
    endpoint: String,
    adapter_id: String,
    limit: usize,
) -> Result<ChannelDeliveryTickSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut channels = ChannelControlClient::new(channel);
    let reply = channels
        .tick_channel_transport_delivery(TickChannelTransportDeliveryRequest {
            adapter_id,
            limit: limit as u32,
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    Ok(map_channel_transport_delivery_tick_snapshot(reply))
}

pub async fn run_feishu_transport_check(
    endpoint: String,
    adapter_id: String,
) -> Result<FeishuCheckSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(endpoint.as_str()).await?;
    let mut channels = ChannelControlClient::new(channel);
    let reply = channels
        .run_feishu_transport_check(RunFeishuTransportCheckRequest {
            adapter_id,
            operator_id: "operator:cli".to_owned(),
        })
        .await
        .map_err(crate::connect::map_status)?
        .into_inner();
    let check = reply.check.ok_or_else(|| ClientError::RpcFailed {
        code: "MISSING_FIELD".to_owned(),
        message: "feishu check snapshot missing".to_owned(),
    })?;
    Ok(FeishuCheckSnapshot {
        adapter_id: check.adapter_id,
        state: check.state,
        reason_code: check.reason_code,
        transport: check.transport,
        endpoint_host_summary: check.endpoint_host_summary,
        credential_ref_summary: check.credential_ref_summary,
        trust_posture: check.trust_posture,
        network_egress_posture: check.network_egress_posture,
        redaction_marker: check.redaction_marker,
        message: check.message,
        checked_at: check.checked_at,
    })
}
