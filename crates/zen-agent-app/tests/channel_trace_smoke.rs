use anyhow::{anyhow, Result};
use async_trait::async_trait;
use std::collections::HashMap;
use std::sync::Mutex;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_app::{
    create_or_recover_channel_trace, inspect_channel_trace_snapshot, ChannelBindingReviewRequest,
    ChannelIngressRequest,
};
use zen_agent_domain::{ChannelId, ChannelTraceId, ChannelTraceRecord};
use zen_agent_ports::{ChannelTraceProjectionRecord, ChannelTraceQuery, ChannelTraceStorePort};

#[derive(Default)]
struct MemoryTraceStore {
    fail_writes: bool,
    traces: Mutex<HashMap<(ChannelId, String), ChannelTraceRecord>>,
}

#[async_trait]
impl ChannelTraceStorePort for MemoryTraceStore {
    async fn record_channel_trace(&self, trace: ChannelTraceRecord) -> Result<ChannelTraceRecord> {
        if self.fail_writes {
            return Err(anyhow!("fixture trace write failed"));
        }
        let key = (trace.channel_id.clone(), trace.external_message_id.clone());
        let mut traces = self.traces.lock().expect("trace lock");
        Ok(traces.entry(key).or_insert(trace).clone())
    }

    async fn get_channel_trace(
        &self,
        trace_id: &ChannelTraceId,
    ) -> Result<Option<ChannelTraceRecord>> {
        Ok(self
            .traces
            .lock()
            .expect("trace lock")
            .values()
            .find(|trace| &trace.channel_trace_id == trace_id)
            .cloned())
    }

    async fn inspect_channel_trace(
        &self,
        _trace_id: &ChannelTraceId,
    ) -> Result<Option<ChannelTraceProjectionRecord>> {
        Ok(None)
    }

    async fn get_channel_trace_by_ingress_identity(
        &self,
        channel_id: &ChannelId,
        external_message_id: &str,
    ) -> Result<Option<ChannelTraceRecord>> {
        Ok(self
            .traces
            .lock()
            .expect("trace lock")
            .get(&(channel_id.clone(), external_message_id.to_owned()))
            .cloned())
    }

    async fn list_channel_traces(
        &self,
        query: ChannelTraceQuery,
    ) -> Result<Vec<ChannelTraceRecord>> {
        let mut traces = self
            .traces
            .lock()
            .expect("trace lock")
            .values()
            .filter(|trace| {
                query
                    .channel_id
                    .as_ref()
                    .is_none_or(|channel_id| &trace.channel_id == channel_id)
            })
            .cloned()
            .collect::<Vec<_>>();
        traces.sort_by(|left, right| right.created_at.cmp(&left.created_at));
        traces.truncate(query.bounded_limit());
        Ok(traces)
    }
}

#[tokio::test]
async fn trace_workflow_creates_then_recovers_one_ingress_identity() {
    let store = MemoryTraceStore::default();
    let channel_id = ChannelId(Uuid::new_v4());
    let now = OffsetDateTime::now_utc();

    let first = create_or_recover_channel_trace(&store, channel_id.clone(), "message-1", now).await;
    let duplicate = create_or_recover_channel_trace(
        &store,
        channel_id,
        "message-1",
        now + time::Duration::seconds(1),
    )
    .await;

    assert!(first.channel_trace_id.is_some());
    assert_eq!(duplicate.channel_trace_id, first.channel_trace_id);
    assert_eq!(duplicate.degraded_marker, None);
}

#[tokio::test]
async fn trace_workflow_degrades_without_blocking_when_anchor_write_fails() {
    let store = MemoryTraceStore {
        fail_writes: true,
        ..MemoryTraceStore::default()
    };
    let result = create_or_recover_channel_trace(
        &store,
        ChannelId(Uuid::new_v4()),
        "message-1",
        OffsetDateTime::now_utc(),
    )
    .await;

    assert_eq!(result.channel_trace_id, None);
    assert_eq!(
        result.degraded_marker.as_deref(),
        Some("channel_trace_record_failed")
    );
}

#[tokio::test]
async fn ingress_trace_store_failure_returns_degraded_context() {
    let store = MemoryTraceStore {
        fail_writes: true,
        ..MemoryTraceStore::default()
    };

    let result = create_or_recover_channel_trace(
        &store,
        ChannelId(Uuid::new_v4()),
        "ingress-message-1",
        OffsetDateTime::now_utc(),
    )
    .await;

    assert_eq!(result.channel_trace_id, None);
    assert_eq!(
        result.degraded_marker.as_deref(),
        Some("channel_trace_record_failed")
    );
}

#[tokio::test]
async fn trace_workflow_reports_unknown_full_id_as_unavailable() -> Result<()> {
    let snapshot = inspect_channel_trace_snapshot(
        &MemoryTraceStore::default(),
        &ChannelTraceId(Uuid::new_v4()),
    )
    .await?;
    assert_eq!(snapshot.trace_state, "UNAVAILABLE");
    assert_eq!(snapshot.channel_trace_id, None);
    Ok(())
}

#[tokio::test]
async fn runtime_channel_service_exposes_trace_inspect_and_bounded_list() -> Result<()> {
    let app = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let unknown_trace_id = Uuid::new_v4().to_string();

    let snapshot = app
        .channel()
        .inspect_channel_trace(&unknown_trace_id)
        .await?;
    assert_eq!(snapshot.trace_state, "UNAVAILABLE");
    assert_eq!(snapshot.channel_trace_id, None);
    assert!(app.channel().list_channel_traces(None, 0).await?.is_empty());

    Ok(())
}

#[tokio::test]
async fn end_to_end_channel_trace_inspect_reaches_sent_delivery() -> Result<()> {
    let app = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    app.channel().ensure_builtin_channel_seeds().await?;
    app.channel()
        .enable_channel_by_adapter_id("email.default")
        .await?;
    app.channel()
        .approve_channel_binding(ChannelBindingReviewRequest {
            adapter_id: "email.default".to_owned(),
            external_user_id: "trace@example.com".to_owned(),
            external_thread_id: "subject:trace-e2e".to_owned(),
            workspace_id: "default".to_owned(),
            session_id: None,
            reason: "approve trace acceptance".to_owned(),
            operator_id: "operator:test".to_owned(),
        })
        .await?;

    let ingress = app
        .channel()
        .submit_channel_ingress(ChannelIngressRequest {
            adapter_id: "email.default".to_owned(),
            external_message_id: "trace-e2e-message".to_owned(),
            external_thread_id: "subject:trace-e2e".to_owned(),
            external_user_id: "trace@example.com".to_owned(),
            text: "raw prompt fixture must stay private".to_owned(),
            attachments_json: r#"[{"body":"raw attachment fixture"}]"#.to_owned(),
            cursor: None,
            received_at: None,
            skill_names: vec![],
        })
        .await?;
    app.channel()
        .tick_channel_transport_delivery("email.default", 10)
        .await?;

    let trace_id = ingress.channel_trace_id.clone().expect("trace id");
    let snapshot = app.channel().inspect_channel_trace(&trace_id).await?;
    assert_eq!(snapshot.trace_state, "AVAILABLE");
    assert_eq!(snapshot.channel_trace_id, ingress.channel_trace_id);
    assert_eq!(snapshot.ingress_disposition.as_deref(), Some("ACCEPTED"));
    assert!(snapshot
        .session_id_summary
        .as_deref()
        .is_some_and(|value| value.starts_with("session:***")));
    assert!(snapshot
        .task_id_summary
        .as_deref()
        .is_some_and(|value| value.starts_with("task:***")));
    assert!(snapshot.egress_event_id.is_some());
    assert!(snapshot.delivery_attempt_id.is_some());
    assert_eq!(snapshot.delivery_state.as_deref(), Some("SENT"));
    assert!(snapshot
        .adapter_payload_hash
        .as_deref()
        .is_some_and(|value| value.starts_with("sha256:")));
    let rendered = format!("{snapshot:?}");
    assert!(!rendered.contains("raw prompt fixture"));
    assert!(!rendered.contains("raw attachment fixture"));
    assert!(!rendered.contains("fixture-send-email.default"));

    Ok(())
}

#[tokio::test]
async fn channel_trace_list_is_bounded_ordered_and_privacy_safe() -> Result<()> {
    let app = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    app.channel().ensure_builtin_channel_seeds().await?;
    app.channel()
        .enable_channel_by_adapter_id("email.default")
        .await?;

    for index in 0..105 {
        app.channel()
            .submit_channel_ingress(ChannelIngressRequest {
                adapter_id: "email.default".to_owned(),
                external_message_id: format!("raw-provider-message-id-{index}"),
                external_thread_id: "private-thread-fixture".to_owned(),
                external_user_id: "private-user-fixture".to_owned(),
                text: "raw prompt fixture".to_owned(),
                attachments_json: r#"[{"body":"raw attachment fixture"}]"#.to_owned(),
                cursor: None,
                received_at: None,
                skill_names: vec![],
            })
            .await?;
    }

    assert_eq!(app.channel().list_channel_traces(None, 0).await?.len(), 1);
    let listed = app.channel().list_channel_traces(None, 500).await?;
    assert_eq!(listed.len(), 100);
    assert!(listed
        .windows(2)
        .all(|pair| pair[0].created_at >= pair[1].created_at));
    let rendered = format!("{listed:?}");
    for forbidden in [
        "private-thread-fixture",
        "private-user-fixture",
        "raw prompt fixture",
        "raw attachment fixture",
        "raw-provider-message-id",
    ] {
        assert!(!rendered.contains(forbidden), "list leaked {forbidden}");
    }

    Ok(())
}
