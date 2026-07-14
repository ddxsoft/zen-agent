use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use time::OffsetDateTime;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_app::{ChannelBindingReviewRequest, RuntimeTestBuilder};
use zen_agent_domain::ChannelDeliveryGovernancePolicy;
use zen_agent_ports::{
    ChannelAdapterPort, ChannelCheckHandle, ChannelDeliveryGovernanceStatePort,
    ChannelInboundHandle, ChannelOutboundHandle, ChannelStorePort, ChannelStreamCapability,
    ChannelStreamHandle, ChannelTransportRegistryDiagnostic, ChannelTransportRegistryPort,
};
#[test]
fn governance_workflow_contract_is_centralized_and_utf8_exact() {
    let source = include_str!("../src/channel/workflow/governance.rs");
    for required in [
        "pub(crate) struct ChannelDeliveryGovernanceRequest",
        "pub(crate) struct ChannelDeliveryGovernanceOutcome",
        "pub(crate) async fn evaluate_and_admit_channel_delivery",
        "evaluate_channel_delivery_governance",
        "admit_or_expand_channel_delivery",
        "ChannelDeliveryGovernanceReason::DependencyUnavailable",
        "ChannelDeliveryGovernanceDisposition::Paused",
        "ChannelDeliveryGovernanceDisposition::Retry",
        "ChannelDeliveryGovernanceDisposition::DeadLetter",
    ] {
        assert!(
            source.contains(required),
            "missing governance contract: {required}"
        );
    }
    assert!(source.contains("body_bytes"));
    assert!(!source.contains(".chars().count()"));
    assert!(source.contains("Err(_) => return dependency_unavailable"));
    assert_eq!("治理🙂".as_bytes().len(), 10);
}

#[derive(Default)]
struct NoCallRegistry {
    calls: AtomicUsize,
}

impl NoCallRegistry {
    fn unexpected<T>(&self) -> Result<T> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Err(anyhow!("governance must prevent registry resolution"))
    }
}

#[async_trait]
impl ChannelTransportRegistryPort for NoCallRegistry {
    async fn resolve_adapter(&self, _: &str) -> Result<Arc<dyn ChannelAdapterPort>> {
        self.unexpected()
    }
    async fn resolve_inbound_transport(&self, _: &str) -> Result<Option<ChannelInboundHandle>> {
        self.unexpected()
    }
    async fn resolve_outbound_transport(&self, _: &str) -> Result<Option<ChannelOutboundHandle>> {
        self.unexpected()
    }
    async fn resolve_check_transport(&self, _: &str) -> Result<Option<ChannelCheckHandle>> {
        self.unexpected()
    }
    async fn resolve_stream_transport(&self, _: &str) -> Result<Option<ChannelStreamHandle>> {
        self.unexpected()
    }
    async fn stream_capability(&self, _: &str) -> Result<ChannelStreamCapability> {
        self.unexpected()
    }
    async fn diagnose_adapter(&self, _: &str) -> Result<ChannelTransportRegistryDiagnostic> {
        self.unexpected()
    }
}

#[tokio::test]
async fn non_allow_never_calls_adapter_for_utf8_rate_limit() -> Result<()> {
    let mut path = std::env::temp_dir();
    path.push(format!(
        "zen-agent-governance-gate-{}.sqlite3",
        uuid::Uuid::new_v4()
    ));
    let db_url = format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"));
    let registry = Arc::new(NoCallRegistry::default());
    let app = RuntimeTestBuilder::sqlite()
        .with_database_url(db_url.clone())
        .with_channel_transport_registry(registry.clone())
        .build_app()
        .await?;
    app.channel().ensure_builtin_channel_seeds().await?;
    app.channel()
        .enable_channel_by_adapter_id("email.default")
        .await?;
    app.channel()
        .approve_channel_binding(ChannelBindingReviewRequest {
            adapter_id: "email.default".to_owned(),
            external_user_id: "governance@example.com".to_owned(),
            external_thread_id: "subject:governance".to_owned(),
            workspace_id: "default".to_owned(),
            session_id: None,
            reason: "governance fixture".to_owned(),
            operator_id: "operator:test".to_owned(),
        })
        .await?;
    let binding = app
        .channel()
        .list_channel_thread_bindings(Some("email.default"))
        .await?
        .into_iter()
        .find(|binding| binding.external_thread_id == "subject:governance")
        .expect("governance binding");
    app.channel()
        .queue_channel_assistant_response_for_thread(
            &binding.thread_binding_id,
            "治理🙂".to_owned(),
        )
        .await?;

    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let channel = store
        .get_channel_by_adapter_id("email.default")
        .await?
        .expect("email channel");
    store
        .upsert_channel_delivery_governance_policy(
            &channel.channel_id,
            ChannelDeliveryGovernancePolicy {
                enforcement_enabled: true,
                rate_window_seconds: 60,
                rate_max_messages: 10,
                rate_max_body_bytes: 9,
                quota_window_seconds: 3_600,
                quota_max_messages: 100,
                quota_max_body_bytes: 10_000,
            },
            OffsetDateTime::now_utc(),
        )
        .await?;

    let tick = app
        .channel()
        .tick_channel_transport_delivery("email.default", 10)
        .await?;
    assert_eq!(tick.retry_scheduled, 1);
    assert_eq!(registry.calls.load(Ordering::SeqCst), 0);
    let attempt = &app.channel().list_channel_delivery_attempts(1).await?[0];
    assert_eq!(attempt.governance_decision.as_deref(), Some("RETRY"));
    assert_eq!(
        attempt.governance_reason_code.as_deref(),
        Some("channel.delivery.rate_limited")
    );
    Ok(())
}

#[test]
fn m5_public_lifecycle_acceptance_matrix_is_bound_to_behavioral_tests() {
    let delivery = include_str!("channel_delivery_smoke.rs");
    let stream = include_str!("channel_stream_delivery_smoke.rs");
    let pairing = include_str!("channel_pairing_smoke.rs");
    let trace = include_str!("channel_trace_smoke.rs");
    for (source, required) in [
        (
            delivery,
            "delegated_delivery_revalidates_revoked_scope_before_adapter",
        ),
        (
            delivery,
            "scoped_auto_scheduled_send_enters_delivery_outbox_with_matching_delegation",
        ),
        (
            stream,
            "governance_body_expansion_blocks_stream_adapter_mutations",
        ),
        (
            pairing,
            "pairing_delivery_result_has_fixed_status_and_stale_challenge_is_not_sent",
        ),
        (
            trace,
            "governance_delivery_snapshot_exposes_only_bounded_audit_fields",
        ),
    ] {
        assert!(
            source.contains(required),
            "missing M5 lifecycle behavior: {required}"
        );
    }
}
