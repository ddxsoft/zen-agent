use anyhow::{anyhow, Result};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    ChannelBindingDecision, ChannelBindingDecisionId, ChannelBindingDecisionKind,
    ChannelIdentityBinding, ChannelIdentityBindingId, ChannelIdentityBindingState,
    ChannelThreadBinding, ChannelThreadBindingId, ChannelThreadBindingState, SessionId,
};
use zen_agent_ports::ChannelStorePort;

use crate::{
    app::contracts::ChannelSessionResolver,
    channel::{
        api::ChannelBindingReviewRequest,
        snapshot::{
            ChannelBindingDecisionSnapshot, ChannelIdentityBindingSnapshot,
            ChannelThreadBindingSnapshot,
        },
    },
};

pub async fn reject_channel_binding(
    channels: &dyn ChannelStorePort,
    request: ChannelBindingReviewRequest,
) -> Result<ChannelBindingDecisionSnapshot> {
    let Some(channel) = channels
        .get_channel_by_adapter_id(&request.adapter_id)
        .await?
    else {
        return Err(anyhow!("channel not found: {}", request.adapter_id));
    };
    let now = OffsetDateTime::now_utc();
    let identity = match channels
        .get_identity_binding(&channel.channel_id, &request.external_user_id)
        .await?
    {
        Some(mut binding) => {
            binding.state = ChannelIdentityBindingState::Rejected;
            channels.upsert_identity_binding(binding).await?
        }
        None => {
            let mut binding = ChannelIdentityBinding::new(
                Uuid::new_v4(),
                channel.channel_id.clone(),
                request.external_user_id.clone(),
                request.workspace_id.clone(),
                now,
            );
            binding.state = ChannelIdentityBindingState::Rejected;
            channels.upsert_identity_binding(binding).await?
        }
    };
    if let Some(mut binding) = channels
        .get_thread_binding(&channel.channel_id, &request.external_thread_id)
        .await?
    {
        binding.state = ChannelThreadBindingState::Rejected;
        channels.upsert_thread_binding(binding).await?;
    }
    let decision = channels
        .record_binding_decision(ChannelBindingDecision {
            binding_decision_id: ChannelBindingDecisionId(Uuid::new_v4()),
            channel_trace_id: None,
            channel_id: channel.channel_id,
            external_user_id: request.external_user_id,
            external_thread_id: request.external_thread_id,
            identity_binding_id: Some(identity.identity_binding_id),
            thread_binding_id: None,
            decision_kind: ChannelBindingDecisionKind::Rejected,
            reason: request.reason,
            operator_id: request.operator_id,
            created_at: now,
        })
        .await?;
    build_channel_binding_decision_snapshot(decision, channel.adapter_id)
}

pub async fn approve_channel_binding(
    channels: &dyn ChannelStorePort,
    sessions: &dyn ChannelSessionResolver,
    request: ChannelBindingReviewRequest,
) -> Result<ChannelBindingDecisionSnapshot> {
    let Some(channel) = channels
        .get_channel_by_adapter_id(&request.adapter_id)
        .await?
    else {
        return Err(anyhow!("channel not found: {}", request.adapter_id));
    };
    let now = OffsetDateTime::now_utc();
    let identity = match channels
        .get_identity_binding(&channel.channel_id, &request.external_user_id)
        .await?
    {
        Some(mut binding) => {
            binding.state = ChannelIdentityBindingState::Active;
            binding.workspace_id = request.workspace_id.clone();
            channels.upsert_identity_binding(binding).await?
        }
        None => {
            channels
                .upsert_identity_binding(ChannelIdentityBinding::new(
                    Uuid::new_v4(),
                    channel.channel_id.clone(),
                    request.external_user_id.clone(),
                    request.workspace_id.clone(),
                    now,
                ))
                .await?
        }
    };
    let session = if let Some(session_id) = request.session_id.as_deref() {
        let session_id = SessionId(Uuid::parse_str(session_id)?);
        sessions
            .get_channel_session(&session_id)
            .await?
            .ok_or_else(|| anyhow!("session not found"))?
    } else {
        sessions.create_channel_session().await?
    };
    let thread = match channels
        .get_thread_binding(&channel.channel_id, &request.external_thread_id)
        .await?
    {
        Some(mut binding) => {
            binding.session_id = session.session_id.clone();
            binding.workspace_id = request.workspace_id.clone();
            binding.state = ChannelThreadBindingState::Active;
            channels.upsert_thread_binding(binding).await?
        }
        None => {
            channels
                .upsert_thread_binding(ChannelThreadBinding::new(
                    Uuid::new_v4(),
                    channel.channel_id.clone(),
                    request.external_thread_id.clone(),
                    session.session_id.clone(),
                    request.workspace_id.clone(),
                    now,
                ))
                .await?
        }
    };
    let decision = channels
        .record_binding_decision(ChannelBindingDecision::approved(
            ChannelBindingDecisionId(Uuid::new_v4()),
            channel.channel_id,
            request.external_user_id,
            request.external_thread_id,
            Some(identity.identity_binding_id),
            Some(thread.thread_binding_id),
            request.reason,
            request.operator_id,
            now,
        ))
        .await?;
    build_channel_binding_decision_snapshot(decision, channel.adapter_id)
}

pub async fn reset_channel_identity_binding(
    channels: &dyn ChannelStorePort,
    binding_id: &str,
    reason: String,
    operator_id: String,
) -> Result<Option<ChannelIdentityBindingSnapshot>> {
    let binding_id = ChannelIdentityBindingId(Uuid::parse_str(binding_id)?);
    let Some(binding) = channels
        .update_identity_binding_state(&binding_id, ChannelIdentityBindingState::Reset)
        .await?
    else {
        return Ok(None);
    };
    let Some(channel) = channels.get_channel(&binding.channel_id).await? else {
        return Ok(None);
    };
    channels
        .record_binding_decision(ChannelBindingDecision {
            binding_decision_id: ChannelBindingDecisionId(Uuid::new_v4()),
            channel_trace_id: None,
            channel_id: binding.channel_id.clone(),
            external_user_id: binding.external_user_id.clone(),
            external_thread_id: "*".to_owned(),
            identity_binding_id: Some(binding.identity_binding_id.clone()),
            thread_binding_id: None,
            decision_kind: ChannelBindingDecisionKind::Reset,
            reason,
            operator_id,
            created_at: OffsetDateTime::now_utc(),
        })
        .await?;
    Ok(Some(ChannelIdentityBindingSnapshot {
        identity_binding_id: binding.identity_binding_id.0.to_string(),
        adapter_id: channel.adapter_id,
        external_user_id: binding.external_user_id,
        workspace_id: binding.workspace_id,
        state: binding.state.as_str().to_owned(),
    }))
}

pub async fn reset_channel_thread_binding(
    channels: &dyn ChannelStorePort,
    binding_id: &str,
    reason: String,
    operator_id: String,
) -> Result<Option<ChannelThreadBindingSnapshot>> {
    let binding_id = ChannelThreadBindingId(Uuid::parse_str(binding_id)?);
    let Some(binding) = channels
        .update_thread_binding_state(&binding_id, ChannelThreadBindingState::Reset)
        .await?
    else {
        return Ok(None);
    };
    let Some(channel) = channels.get_channel(&binding.channel_id).await? else {
        return Ok(None);
    };
    channels
        .record_binding_decision(ChannelBindingDecision {
            binding_decision_id: ChannelBindingDecisionId(Uuid::new_v4()),
            channel_trace_id: None,
            channel_id: binding.channel_id.clone(),
            external_user_id: "*".to_owned(),
            external_thread_id: binding.external_thread_id.clone(),
            identity_binding_id: None,
            thread_binding_id: Some(binding.thread_binding_id.clone()),
            decision_kind: ChannelBindingDecisionKind::Reset,
            reason,
            operator_id,
            created_at: OffsetDateTime::now_utc(),
        })
        .await?;
    Ok(Some(build_channel_thread_binding_snapshot(
        binding,
        channel.adapter_id,
    )))
}

pub async fn rebind_channel_thread(
    channels: &dyn ChannelStorePort,
    binding_id: &str,
    session_id: &str,
    workspace_id: String,
    reason: String,
    operator_id: String,
) -> Result<Option<ChannelThreadBindingSnapshot>> {
    let binding_id = ChannelThreadBindingId(Uuid::parse_str(binding_id)?);
    let session_id = SessionId(Uuid::parse_str(session_id)?);
    let Some(binding) = channels
        .rebind_thread(&binding_id, session_id, workspace_id)
        .await?
    else {
        return Ok(None);
    };
    let Some(channel) = channels.get_channel(&binding.channel_id).await? else {
        return Ok(None);
    };
    channels
        .record_binding_decision(ChannelBindingDecision {
            binding_decision_id: ChannelBindingDecisionId(Uuid::new_v4()),
            channel_trace_id: None,
            channel_id: binding.channel_id.clone(),
            external_user_id: "*".to_owned(),
            external_thread_id: binding.external_thread_id.clone(),
            identity_binding_id: None,
            thread_binding_id: Some(binding.thread_binding_id.clone()),
            decision_kind: ChannelBindingDecisionKind::Rebound,
            reason,
            operator_id,
            created_at: OffsetDateTime::now_utc(),
        })
        .await?;
    Ok(Some(build_channel_thread_binding_snapshot(
        binding,
        channel.adapter_id,
    )))
}

fn build_channel_thread_binding_snapshot(
    binding: ChannelThreadBinding,
    adapter_id: String,
) -> ChannelThreadBindingSnapshot {
    ChannelThreadBindingSnapshot {
        thread_binding_id: binding.thread_binding_id.0.to_string(),
        adapter_id,
        external_thread_id: binding.external_thread_id,
        session_id: binding.session_id.0.to_string(),
        state: binding.state.as_str().to_owned(),
    }
}

fn build_channel_binding_decision_snapshot(
    decision: ChannelBindingDecision,
    adapter_id: String,
) -> Result<ChannelBindingDecisionSnapshot> {
    Ok(ChannelBindingDecisionSnapshot {
        binding_decision_id: decision.binding_decision_id.0.to_string(),
        adapter_id,
        external_user_id: decision.external_user_id,
        external_thread_id: decision.external_thread_id,
        decision_kind: decision.decision_kind.as_str().to_owned(),
        reason: decision.reason,
        operator_id: decision.operator_id,
        created_at: crate::shared::time::format_rfc3339(decision.created_at)?,
    })
}
