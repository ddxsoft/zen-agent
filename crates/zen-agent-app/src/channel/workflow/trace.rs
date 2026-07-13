use anyhow::Result;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{ChannelId, ChannelTraceId, ChannelTraceRecord};
use zen_agent_ports::{ChannelTraceProjectionRecord, ChannelTraceQuery, ChannelTraceStorePort};

use crate::{
    channel::snapshot::{ChannelTraceListItemSnapshot, ChannelTraceSnapshot},
    shared::time::format_rfc3339,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelTraceContext {
    pub channel_trace_id: Option<ChannelTraceId>,
    pub degraded_marker: Option<String>,
}

pub async fn create_or_recover_channel_trace(
    traces: &dyn ChannelTraceStorePort,
    channel_id: ChannelId,
    external_message_id: &str,
    now: OffsetDateTime,
) -> ChannelTraceContext {
    let proposed = ChannelTraceRecord {
        channel_trace_id: ChannelTraceId(Uuid::new_v4()),
        channel_id,
        external_message_id: external_message_id.to_owned(),
        created_at: now,
        updated_at: now,
    };
    match traces.record_channel_trace(proposed).await {
        Ok(stored) => ChannelTraceContext {
            channel_trace_id: Some(stored.channel_trace_id),
            degraded_marker: None,
        },
        Err(_) => ChannelTraceContext {
            channel_trace_id: None,
            degraded_marker: Some("channel_trace_record_failed".to_owned()),
        },
    }
}

pub async fn inspect_channel_trace_snapshot(
    traces: &dyn ChannelTraceStorePort,
    channel_trace_id: &ChannelTraceId,
) -> Result<ChannelTraceSnapshot> {
    let Some(projection) = traces.inspect_channel_trace(channel_trace_id).await? else {
        return Ok(unavailable_snapshot());
    };
    snapshot_from_projection(projection)
}

pub async fn list_channel_trace_snapshots(
    traces: &dyn ChannelTraceStorePort,
    query: ChannelTraceQuery,
) -> Result<Vec<ChannelTraceListItemSnapshot>> {
    let anchors = traces.list_channel_traces(query).await?;
    let mut snapshots = Vec::with_capacity(anchors.len());
    for anchor in anchors {
        let Some(projection) = traces
            .inspect_channel_trace(&anchor.channel_trace_id)
            .await?
        else {
            continue;
        };
        snapshots.push(ChannelTraceListItemSnapshot {
            channel_trace_id: projection.trace.channel_trace_id.0.to_string(),
            adapter_id: projection.adapter_id,
            channel_kind: projection.channel_kind,
            ingress_disposition: projection.ingress_disposition,
            delivery_state: projection.delivery_state,
            created_at: format_rfc3339(projection.trace.created_at)?,
            updated_at: format_rfc3339(projection.trace.updated_at)?,
        });
    }
    Ok(snapshots)
}

fn snapshot_from_projection(
    projection: ChannelTraceProjectionRecord,
) -> Result<ChannelTraceSnapshot> {
    Ok(ChannelTraceSnapshot {
        trace_state: "AVAILABLE".to_owned(),
        channel_trace_id: Some(projection.trace.channel_trace_id.0.to_string()),
        adapter_id: Some(projection.adapter_id),
        channel_kind: Some(projection.channel_kind),
        ingress_disposition: projection.ingress_disposition,
        binding_decision_kind: projection.binding_decision_kind,
        binding_reason_summary: projection.binding_reason_summary,
        session_id_summary: projection.session_id_summary,
        task_id_summary: projection.task_id_summary,
        command_outcome: projection.command_outcome,
        pairing_outcome: projection.pairing_outcome,
        egress_event_id: projection.egress_event_id,
        delivery_attempt_id: projection.delivery_attempt_id,
        delivery_state: projection.delivery_state,
        governance_reason_code: projection.governance_reason_code,
        provider_message_id_summary: projection.provider_message_id_summary,
        adapter_payload_hash: projection.adapter_payload_hash,
        created_at: Some(format_rfc3339(projection.trace.created_at)?),
        ingress_recorded_at: optional_timestamp(projection.ingress_recorded_at)?,
        binding_decided_at: optional_timestamp(projection.binding_decided_at)?,
        egress_created_at: optional_timestamp(projection.egress_created_at)?,
        delivery_updated_at: optional_timestamp(projection.delivery_updated_at)?,
    })
}

fn optional_timestamp(value: Option<OffsetDateTime>) -> Result<Option<String>> {
    value.map(format_rfc3339).transpose()
}

fn unavailable_snapshot() -> ChannelTraceSnapshot {
    ChannelTraceSnapshot {
        trace_state: "UNAVAILABLE".to_owned(),
        channel_trace_id: None,
        adapter_id: None,
        channel_kind: None,
        ingress_disposition: None,
        binding_decision_kind: None,
        binding_reason_summary: None,
        session_id_summary: None,
        task_id_summary: None,
        command_outcome: None,
        pairing_outcome: None,
        egress_event_id: None,
        delivery_attempt_id: None,
        delivery_state: None,
        governance_reason_code: None,
        provider_message_id_summary: None,
        adapter_payload_hash: None,
        created_at: None,
        ingress_recorded_at: None,
        binding_decided_at: None,
        egress_created_at: None,
        delivery_updated_at: None,
    }
}
