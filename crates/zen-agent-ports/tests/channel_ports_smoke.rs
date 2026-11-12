use async_trait::async_trait;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    Channel, ChannelBindingDecision, ChannelBindingDecisionId, ChannelCapability, ChannelId,
    ChannelIdentityBinding, ChannelIdentityBindingId, ChannelIdentityBindingState,
    ChannelIngressDiagnostic, ChannelKind, ChannelPairingPolicy, ChannelRiskClass,
    ChannelTaskDeliveryLink, ChannelThreadBinding, ChannelThreadBindingId,
    ChannelThreadBindingState, DeliveryAttempt, DeliveryAttemptId, EgressEvent, EgressEventId,
    FeishuCallbackEventMode, FeishuCallbackEvidence, FeishuCallbackReceipt,
    FeishuChannelCheckEvidence, FeishuChannelConfig, FeishuChannelConfigId,
    FeishuChannelReadinessState, FeishuChannelReasonCode, IngressEvent, SessionId, TaskId,
};
use zen_agent_ports::{
    ChannelAdapterPort, ChannelAdapterTestResult, ChannelStorePort, ChannelTransportPort,
    ChannelWorkerLeaseAcquireRequest, ChannelWorkerLeaseAcquireResult, ChannelWorkerLeasePort,
    ChannelWorkerLeaseTickRecordRequest, FeishuCallbackHeaders, FeishuCallbackVerificationRequest,
    FeishuCallbackVerificationResult, FeishuCallbackVerifierPort, FeishuOutboundTransportPort,
    FeishuSendTextRequest, FeishuSendTextResult, FeishuTransportCheckRequest,
    FeishuTransportCheckResult, NormalizedChannelInbound, OutboundChannelMessage,
    TransportPollBatch, TransportSendOutcome, TransportTestResult,
};

#[tokio::test]
async fn channel_ports_define_store_and_adapter_contracts() -> anyhow::Result<()> {
    #[derive(Clone, Default)]
    struct NoopAdapter;

    #[async_trait]
    impl ChannelAdapterPort for NoopAdapter {
        async fn normalize_inbound(
            &self,
            raw_payload_json: String,
        ) -> anyhow::Result<NormalizedChannelInbound> {
            Ok(NormalizedChannelInbound {
                external_message_id: "msg-1".to_owned(),
                external_thread_id: "thread-1".to_owned(),
                external_user_id: "user-1".to_owned(),
                text: raw_payload_json,
                attachments_json: "[]".to_owned(),
            })
        }

        async fn render_outbound(
            &self,
            event: &EgressEvent,
        ) -> anyhow::Result<OutboundChannelMessage> {
            Ok(OutboundChannelMessage {
                external_thread_id: "thread-1".to_owned(),
                body_text: event.body_text.clone(),
                payload_json: "{}".to_owned(),
            })
        }

        async fn test_channel(&self) -> anyhow::Result<ChannelAdapterTestResult> {
            Ok(ChannelAdapterTestResult {
                adapter_id: "noop".to_owned(),
                status: "READY".to_owned(),
                details: "ok".to_owned(),
            })
        }
    }

    #[derive(Clone, Default)]
    struct NoopTransport;

    #[async_trait]
    impl ChannelTransportPort for NoopTransport {
        async fn test_transport(&self) -> anyhow::Result<TransportTestResult> {
            Ok(TransportTestResult {
                adapter_id: "email.default".to_owned(),
                status: "READY".to_owned(),
                details: "fixture transport ready".to_owned(),
                checked_at: "2026-05-15T00:00:00Z".to_owned(),
            })
        }

        async fn poll_inbound(&self, cursor: Option<String>) -> anyhow::Result<TransportPollBatch> {
            Ok(TransportPollBatch {
                adapter_id: "email.default".to_owned(),
                cursor,
                next_cursor: Some("cursor-1".to_owned()),
                messages: vec![NormalizedChannelInbound {
                    external_message_id: "mail-1".to_owned(),
                    external_thread_id: "subject:pilot".to_owned(),
                    external_user_id: "sender@example.com".to_owned(),
                    text: "hello from fixture".to_owned(),
                    attachments_json: "[]".to_owned(),
                }],
                degraded_reason: None,
            })
        }

        async fn send_outbound(
            &self,
            message: OutboundChannelMessage,
        ) -> anyhow::Result<TransportSendOutcome> {
            Ok(TransportSendOutcome {
                adapter_id: "email.default".to_owned(),
                external_thread_id: message.external_thread_id,
                status: "SENT".to_owned(),
                provider_message_id: Some("fixture-sent-1".to_owned()),
                details: message.body_text,
            })
        }
    }

    let adapter = NoopAdapter;
    let inbound = adapter.normalize_inbound("hello".to_owned()).await?;
    assert_eq!(inbound.external_thread_id, "thread-1");
    assert_eq!(adapter.test_channel().await?.status, "READY");

    let transport = NoopTransport;
    let poll = transport.poll_inbound(None).await?;
    assert_eq!(poll.messages[0].external_message_id, "mail-1");
    assert_eq!(poll.next_cursor.as_deref(), Some("cursor-1"));

    let sent = transport
        .send_outbound(OutboundChannelMessage {
            external_thread_id: "subject:pilot".to_owned(),
            body_text: "reply".to_owned(),
            payload_json: "{}".to_owned(),
        })
        .await?;
    assert_eq!(sent.status, "SENT");
    assert_eq!(transport.test_transport().await?.status, "READY");

    fn assert_store_port<T: ChannelStorePort>() {}
    struct PlaceholderStore;

    #[async_trait]
    impl ChannelWorkerLeasePort for PlaceholderStore {
        async fn acquire_or_renew_channel_delivery_worker_lease(
            &self,
            _request: ChannelWorkerLeaseAcquireRequest,
        ) -> anyhow::Result<ChannelWorkerLeaseAcquireResult> {
            unimplemented!("placeholder lease port")
        }

        async fn release_channel_delivery_worker_lease(
            &self,
            _lease_name: &str,
            _holder_id: &str,
            _now: OffsetDateTime,
        ) -> anyhow::Result<()> {
            unimplemented!("placeholder lease port")
        }

        async fn record_channel_delivery_worker_tick(
            &self,
            _request: ChannelWorkerLeaseTickRecordRequest,
        ) -> anyhow::Result<Option<zen_agent_domain::ChannelDeliveryWorkerLeaseRecord>> {
            unimplemented!("placeholder lease port")
        }

        async fn get_channel_delivery_worker_lease(
            &self,
            _lease_name: &str,
        ) -> anyhow::Result<Option<zen_agent_domain::ChannelDeliveryWorkerLeaseRecord>> {
            unimplemented!("placeholder lease port")
        }
    }

    #[async_trait]
    impl ChannelStorePort for PlaceholderStore {
        async fn upsert_channel(&self, channel: Channel) -> anyhow::Result<Channel> {
            Ok(channel)
        }
        async fn get_channel(&self, _channel_id: &ChannelId) -> anyhow::Result<Option<Channel>> {
            Ok(None)
        }
        async fn update_channel_pairing_policy(
            &self,
            _channel_id: &ChannelId,
            _policy: ChannelPairingPolicy,
        ) -> anyhow::Result<Option<Channel>> {
            Ok(None)
        }
        async fn update_channel_im_controls_enabled(
            &self,
            _channel_id: &ChannelId,
            _enabled: bool,
        ) -> anyhow::Result<Option<Channel>> {
            Ok(None)
        }
        async fn get_channel_by_adapter_id(
            &self,
            _adapter_id: &str,
        ) -> anyhow::Result<Option<Channel>> {
            Ok(None)
        }
        async fn list_channels(&self) -> anyhow::Result<Vec<Channel>> {
            Ok(vec![])
        }
        async fn set_channel_enabled(
            &self,
            _channel_id: &ChannelId,
            _enabled: bool,
        ) -> anyhow::Result<Option<Channel>> {
            Ok(None)
        }
        async fn upsert_identity_binding(
            &self,
            binding: ChannelIdentityBinding,
        ) -> anyhow::Result<ChannelIdentityBinding> {
            Ok(binding)
        }
        async fn reset_identity_binding(
            &self,
            _binding_id: &ChannelIdentityBindingId,
        ) -> anyhow::Result<Option<ChannelIdentityBinding>> {
            Ok(None)
        }
        async fn get_identity_binding(
            &self,
            _channel_id: &ChannelId,
            _external_user_id: &str,
        ) -> anyhow::Result<Option<ChannelIdentityBinding>> {
            Ok(None)
        }
        async fn upsert_thread_binding(
            &self,
            binding: ChannelThreadBinding,
        ) -> anyhow::Result<ChannelThreadBinding> {
            Ok(binding)
        }
        async fn get_thread_binding(
            &self,
            _channel_id: &ChannelId,
            _external_thread_id: &str,
        ) -> anyhow::Result<Option<ChannelThreadBinding>> {
            Ok(None)
        }
        async fn list_thread_bindings(
            &self,
            _channel_id: Option<&ChannelId>,
        ) -> anyhow::Result<Vec<ChannelThreadBinding>> {
            Ok(vec![])
        }
        async fn update_identity_binding_state(
            &self,
            _binding_id: &ChannelIdentityBindingId,
            _state: ChannelIdentityBindingState,
        ) -> anyhow::Result<Option<ChannelIdentityBinding>> {
            Ok(None)
        }
        async fn update_thread_binding_state(
            &self,
            _binding_id: &ChannelThreadBindingId,
            _state: ChannelThreadBindingState,
        ) -> anyhow::Result<Option<ChannelThreadBinding>> {
            Ok(None)
        }
        async fn rebind_thread(
            &self,
            _binding_id: &ChannelThreadBindingId,
            _session_id: SessionId,
            _workspace_id: String,
        ) -> anyhow::Result<Option<ChannelThreadBinding>> {
            Ok(None)
        }
        async fn record_ingress_event(&self, event: IngressEvent) -> anyhow::Result<IngressEvent> {
            Ok(event)
        }
        async fn get_ingress_event_by_external_message_id(
            &self,
            _channel_id: &ChannelId,
            _external_message_id: &str,
        ) -> anyhow::Result<Option<IngressEvent>> {
            Ok(None)
        }
        async fn record_egress_event(&self, event: EgressEvent) -> anyhow::Result<EgressEvent> {
            Ok(event)
        }
        async fn get_egress_event(
            &self,
            _egress_event_id: &EgressEventId,
        ) -> anyhow::Result<Option<EgressEvent>> {
            Ok(None)
        }
        async fn enqueue_delivery_attempt(
            &self,
            attempt: DeliveryAttempt,
        ) -> anyhow::Result<DeliveryAttempt> {
            Ok(attempt)
        }
        async fn get_delivery_attempt(
            &self,
            _attempt_id: &DeliveryAttemptId,
        ) -> anyhow::Result<Option<DeliveryAttempt>> {
            Ok(None)
        }
        async fn get_latest_delivery_for_thread(
            &self,
            _thread_binding_id: &ChannelThreadBindingId,
        ) -> anyhow::Result<Option<zen_agent_ports::LatestChannelDeliveryRecord>> {
            Ok(None)
        }
        async fn enqueue_control_delivery(
            &self,
            _request: zen_agent_ports::ChannelControlDeliveryEnqueueRequest,
        ) -> anyhow::Result<zen_agent_ports::ChannelControlDeliveryEnqueueOutcome> {
            unimplemented!("placeholder channel store")
        }
        async fn record_task_delivery_link(
            &self,
            link: ChannelTaskDeliveryLink,
        ) -> anyhow::Result<ChannelTaskDeliveryLink> {
            Ok(link)
        }
        async fn get_task_delivery_link(
            &self,
            _task_id: &TaskId,
            _delivery_purpose: &str,
        ) -> anyhow::Result<Option<ChannelTaskDeliveryLink>> {
            Ok(None)
        }
        async fn update_delivery_attempt(
            &self,
            attempt: DeliveryAttempt,
        ) -> anyhow::Result<DeliveryAttempt> {
            Ok(attempt)
        }
        async fn list_delivery_attempts(
            &self,
            _limit: usize,
        ) -> anyhow::Result<Vec<DeliveryAttempt>> {
            Ok(vec![])
        }
        async fn list_due_delivery_attempts(
            &self,
            _now: OffsetDateTime,
            _limit: usize,
        ) -> anyhow::Result<Vec<DeliveryAttempt>> {
            Ok(vec![])
        }
        async fn record_binding_decision(
            &self,
            decision: ChannelBindingDecision,
        ) -> anyhow::Result<ChannelBindingDecision> {
            Ok(decision)
        }
        async fn get_binding_decision(
            &self,
            _decision_id: &ChannelBindingDecisionId,
        ) -> anyhow::Result<Option<ChannelBindingDecision>> {
            Ok(None)
        }
        async fn list_binding_decisions(
            &self,
            _channel_id: Option<&ChannelId>,
            _limit: usize,
        ) -> anyhow::Result<Vec<ChannelBindingDecision>> {
            Ok(vec![])
        }
        async fn record_ingress_diagnostic(
            &self,
            diagnostic: ChannelIngressDiagnostic,
        ) -> anyhow::Result<ChannelIngressDiagnostic> {
            Ok(diagnostic)
        }
        async fn get_latest_ingress_diagnostic(
            &self,
            _channel_id: &ChannelId,
            _external_message_id: &str,
        ) -> anyhow::Result<Option<ChannelIngressDiagnostic>> {
            Ok(None)
        }
        async fn list_ingress_diagnostics(
            &self,
            _channel_id: Option<&ChannelId>,
            _limit: usize,
        ) -> anyhow::Result<Vec<ChannelIngressDiagnostic>> {
            Ok(vec![])
        }
        async fn upsert_feishu_channel_config(
            &self,
            config: FeishuChannelConfig,
        ) -> anyhow::Result<FeishuChannelConfig> {
            Ok(config)
        }
        async fn get_feishu_channel_config_by_adapter_id(
            &self,
            _adapter_id: &str,
        ) -> anyhow::Result<Option<FeishuChannelConfig>> {
            Ok(None)
        }
        async fn record_feishu_channel_check_evidence(
            &self,
            evidence: FeishuChannelCheckEvidence,
        ) -> anyhow::Result<FeishuChannelCheckEvidence> {
            Ok(evidence)
        }
        async fn get_latest_feishu_channel_check_evidence(
            &self,
            _adapter_id: &str,
        ) -> anyhow::Result<Option<FeishuChannelCheckEvidence>> {
            Ok(None)
        }
        async fn record_feishu_callback_evidence(
            &self,
            evidence: FeishuCallbackEvidence,
        ) -> anyhow::Result<FeishuCallbackEvidence> {
            Ok(evidence)
        }
        async fn get_latest_feishu_callback_evidence(
            &self,
            _adapter_id: &str,
        ) -> anyhow::Result<Option<FeishuCallbackEvidence>> {
            Ok(None)
        }
        async fn record_feishu_callback_receipt(
            &self,
            receipt: FeishuCallbackReceipt,
        ) -> anyhow::Result<FeishuCallbackReceipt> {
            Ok(receipt)
        }
        async fn get_feishu_callback_receipt_by_event_dedupe_key(
            &self,
            _adapter_id: &str,
            _event_id_dedupe_key: &str,
        ) -> anyhow::Result<Option<FeishuCallbackReceipt>> {
            Ok(None)
        }
        async fn get_feishu_callback_receipt_by_message_dedupe_key(
            &self,
            _adapter_id: &str,
            _message_id_dedupe_key: &str,
        ) -> anyhow::Result<Option<FeishuCallbackReceipt>> {
            Ok(None)
        }
    }
    assert_store_port::<PlaceholderStore>();

    let channel = Channel::new(
        ChannelId(Uuid::new_v4()),
        ChannelKind::Email,
        "email.default",
        ChannelRiskClass::AsyncPersonal,
        vec![ChannelCapability::InboundText],
        OffsetDateTime::now_utc(),
    );
    assert_eq!(channel.kind.as_str(), "EMAIL");
    Ok(())
}

#[tokio::test]
async fn feishu_channel_store_port_exposes_config_and_evidence_contracts() -> anyhow::Result<()> {
    fn assert_store_port<T: ChannelStorePort>() {}

    #[derive(Clone, Default)]
    struct PlaceholderStore;

    #[async_trait]
    impl ChannelWorkerLeasePort for PlaceholderStore {
        async fn acquire_or_renew_channel_delivery_worker_lease(
            &self,
            _request: ChannelWorkerLeaseAcquireRequest,
        ) -> anyhow::Result<ChannelWorkerLeaseAcquireResult> {
            unimplemented!("placeholder lease port")
        }

        async fn release_channel_delivery_worker_lease(
            &self,
            _lease_name: &str,
            _holder_id: &str,
            _now: OffsetDateTime,
        ) -> anyhow::Result<()> {
            unimplemented!("placeholder lease port")
        }

        async fn record_channel_delivery_worker_tick(
            &self,
            _request: ChannelWorkerLeaseTickRecordRequest,
        ) -> anyhow::Result<Option<zen_agent_domain::ChannelDeliveryWorkerLeaseRecord>> {
            unimplemented!("placeholder lease port")
        }

        async fn get_channel_delivery_worker_lease(
            &self,
            _lease_name: &str,
        ) -> anyhow::Result<Option<zen_agent_domain::ChannelDeliveryWorkerLeaseRecord>> {
            unimplemented!("placeholder lease port")
        }
    }

    #[async_trait]
    impl ChannelStorePort for PlaceholderStore {
        async fn upsert_channel(&self, channel: Channel) -> anyhow::Result<Channel> {
            Ok(channel)
        }
        async fn get_channel(&self, _channel_id: &ChannelId) -> anyhow::Result<Option<Channel>> {
            Ok(None)
        }
        async fn update_channel_pairing_policy(
            &self,
            _channel_id: &ChannelId,
            _policy: ChannelPairingPolicy,
        ) -> anyhow::Result<Option<Channel>> {
            Ok(None)
        }
        async fn update_channel_im_controls_enabled(
            &self,
            _channel_id: &ChannelId,
            _enabled: bool,
        ) -> anyhow::Result<Option<Channel>> {
            Ok(None)
        }
        async fn get_channel_by_adapter_id(
            &self,
            _adapter_id: &str,
        ) -> anyhow::Result<Option<Channel>> {
            Ok(None)
        }
        async fn list_channels(&self) -> anyhow::Result<Vec<Channel>> {
            Ok(vec![])
        }
        async fn set_channel_enabled(
            &self,
            _channel_id: &ChannelId,
            _enabled: bool,
        ) -> anyhow::Result<Option<Channel>> {
            Ok(None)
        }
        async fn upsert_identity_binding(
            &self,
            binding: ChannelIdentityBinding,
        ) -> anyhow::Result<ChannelIdentityBinding> {
            Ok(binding)
        }
        async fn reset_identity_binding(
            &self,
            _binding_id: &ChannelIdentityBindingId,
        ) -> anyhow::Result<Option<ChannelIdentityBinding>> {
            Ok(None)
        }
        async fn get_identity_binding(
            &self,
            _channel_id: &ChannelId,
            _external_user_id: &str,
        ) -> anyhow::Result<Option<ChannelIdentityBinding>> {
            Ok(None)
        }
        async fn update_identity_binding_state(
            &self,
            _binding_id: &ChannelIdentityBindingId,
            _state: ChannelIdentityBindingState,
        ) -> anyhow::Result<Option<ChannelIdentityBinding>> {
            Ok(None)
        }
        async fn upsert_thread_binding(
            &self,
            binding: ChannelThreadBinding,
        ) -> anyhow::Result<ChannelThreadBinding> {
            Ok(binding)
        }
        async fn get_thread_binding(
            &self,
            _channel_id: &ChannelId,
            _external_thread_id: &str,
        ) -> anyhow::Result<Option<ChannelThreadBinding>> {
            Ok(None)
        }
        async fn list_thread_bindings(
            &self,
            _channel_id: Option<&ChannelId>,
        ) -> anyhow::Result<Vec<ChannelThreadBinding>> {
            Ok(vec![])
        }
        async fn update_thread_binding_state(
            &self,
            _binding_id: &ChannelThreadBindingId,
            _state: ChannelThreadBindingState,
        ) -> anyhow::Result<Option<ChannelThreadBinding>> {
            Ok(None)
        }
        async fn rebind_thread(
            &self,
            _binding_id: &ChannelThreadBindingId,
            _session_id: SessionId,
            _workspace_id: String,
        ) -> anyhow::Result<Option<ChannelThreadBinding>> {
            Ok(None)
        }
        async fn record_ingress_event(&self, event: IngressEvent) -> anyhow::Result<IngressEvent> {
            Ok(event)
        }
        async fn get_ingress_event_by_external_message_id(
            &self,
            _channel_id: &ChannelId,
            _external_message_id: &str,
        ) -> anyhow::Result<Option<IngressEvent>> {
            Ok(None)
        }
        async fn record_ingress_diagnostic(
            &self,
            diagnostic: ChannelIngressDiagnostic,
        ) -> anyhow::Result<ChannelIngressDiagnostic> {
            Ok(diagnostic)
        }
        async fn get_latest_ingress_diagnostic(
            &self,
            _channel_id: &ChannelId,
            _external_message_id: &str,
        ) -> anyhow::Result<Option<ChannelIngressDiagnostic>> {
            Ok(None)
        }
        async fn list_ingress_diagnostics(
            &self,
            _channel_id: Option<&ChannelId>,
            _limit: usize,
        ) -> anyhow::Result<Vec<ChannelIngressDiagnostic>> {
            Ok(vec![])
        }
        async fn record_egress_event(&self, event: EgressEvent) -> anyhow::Result<EgressEvent> {
            Ok(event)
        }
        async fn get_egress_event(
            &self,
            _egress_event_id: &EgressEventId,
        ) -> anyhow::Result<Option<EgressEvent>> {
            Ok(None)
        }
        async fn enqueue_delivery_attempt(
            &self,
            attempt: DeliveryAttempt,
        ) -> anyhow::Result<DeliveryAttempt> {
            Ok(attempt)
        }
        async fn get_delivery_attempt(
            &self,
            _attempt_id: &DeliveryAttemptId,
        ) -> anyhow::Result<Option<DeliveryAttempt>> {
            Ok(None)
        }
        async fn get_latest_delivery_for_thread(
            &self,
            _thread_binding_id: &ChannelThreadBindingId,
        ) -> anyhow::Result<Option<zen_agent_ports::LatestChannelDeliveryRecord>> {
            Ok(None)
        }
        async fn enqueue_control_delivery(
            &self,
            _request: zen_agent_ports::ChannelControlDeliveryEnqueueRequest,
        ) -> anyhow::Result<zen_agent_ports::ChannelControlDeliveryEnqueueOutcome> {
            unimplemented!("placeholder channel store")
        }
        async fn record_task_delivery_link(
            &self,
            link: ChannelTaskDeliveryLink,
        ) -> anyhow::Result<ChannelTaskDeliveryLink> {
            Ok(link)
        }
        async fn get_task_delivery_link(
            &self,
            _task_id: &TaskId,
            _delivery_purpose: &str,
        ) -> anyhow::Result<Option<ChannelTaskDeliveryLink>> {
            Ok(None)
        }
        async fn update_delivery_attempt(
            &self,
            attempt: DeliveryAttempt,
        ) -> anyhow::Result<DeliveryAttempt> {
            Ok(attempt)
        }
        async fn list_delivery_attempts(
            &self,
            _limit: usize,
        ) -> anyhow::Result<Vec<DeliveryAttempt>> {
            Ok(vec![])
        }
        async fn list_due_delivery_attempts(
            &self,
            _now: OffsetDateTime,
            _limit: usize,
        ) -> anyhow::Result<Vec<DeliveryAttempt>> {
            Ok(vec![])
        }
        async fn record_binding_decision(
            &self,
            decision: ChannelBindingDecision,
        ) -> anyhow::Result<ChannelBindingDecision> {
            Ok(decision)
        }
        async fn get_binding_decision(
            &self,
            _decision_id: &ChannelBindingDecisionId,
        ) -> anyhow::Result<Option<ChannelBindingDecision>> {
            Ok(None)
        }
        async fn list_binding_decisions(
            &self,
            _channel_id: Option<&ChannelId>,
            _limit: usize,
        ) -> anyhow::Result<Vec<ChannelBindingDecision>> {
            Ok(vec![])
        }
        async fn upsert_feishu_channel_config(
            &self,
            config: FeishuChannelConfig,
        ) -> anyhow::Result<FeishuChannelConfig> {
            Ok(config)
        }
        async fn get_feishu_channel_config_by_adapter_id(
            &self,
            _adapter_id: &str,
        ) -> anyhow::Result<Option<FeishuChannelConfig>> {
            Ok(None)
        }
        async fn record_feishu_channel_check_evidence(
            &self,
            evidence: FeishuChannelCheckEvidence,
        ) -> anyhow::Result<FeishuChannelCheckEvidence> {
            Ok(evidence)
        }
        async fn get_latest_feishu_channel_check_evidence(
            &self,
            _adapter_id: &str,
        ) -> anyhow::Result<Option<FeishuChannelCheckEvidence>> {
            Ok(None)
        }
        async fn record_feishu_callback_evidence(
            &self,
            evidence: FeishuCallbackEvidence,
        ) -> anyhow::Result<FeishuCallbackEvidence> {
            Ok(evidence)
        }
        async fn get_latest_feishu_callback_evidence(
            &self,
            _adapter_id: &str,
        ) -> anyhow::Result<Option<FeishuCallbackEvidence>> {
            Ok(None)
        }
        async fn record_feishu_callback_receipt(
            &self,
            receipt: FeishuCallbackReceipt,
        ) -> anyhow::Result<FeishuCallbackReceipt> {
            Ok(receipt)
        }
        async fn get_feishu_callback_receipt_by_event_dedupe_key(
            &self,
            _adapter_id: &str,
            _event_id_dedupe_key: &str,
        ) -> anyhow::Result<Option<FeishuCallbackReceipt>> {
            Ok(None)
        }
        async fn get_feishu_callback_receipt_by_message_dedupe_key(
            &self,
            _adapter_id: &str,
            _message_id_dedupe_key: &str,
        ) -> anyhow::Result<Option<FeishuCallbackReceipt>> {
            Ok(None)
        }
    }

    assert_store_port::<PlaceholderStore>();

    let now = OffsetDateTime::now_utc();
    let config = FeishuChannelConfig {
        app_id: None,
        tenant_key: None,
        config_id: FeishuChannelConfigId(Uuid::new_v4()),
        adapter_id: "feishu.production".to_owned(),
        tenant_key_summary: "tenant:default".to_owned(),
        app_id_summary: "cli_a***prod".to_owned(),
        app_secret_ref: "credential://channel/feishu/app-secret".to_owned(),
        verification_token_ref: "credential://channel/feishu/verification-token".to_owned(),
        encrypt_key_ref: Some("credential://channel/feishu/encrypt-key".to_owned()),
        encrypted_callback_enabled: true,
        bot_user_id_summary: "ou_***bot".to_owned(),
        base_url_host_summary: "open.feishu.cn".to_owned(),
        callback_public_url_summary: "https://agent.example.com/feishu/callback".to_owned(),
        event_mode: FeishuCallbackEventMode::CallbackHttp,
        enabled_event_types: vec!["im.message.receive_v1".to_owned()],
        allowed_chat_types: vec!["group".to_owned()],
        outbound_text_enabled: true,
        network_egress_policy_ref: Some("trust://egress/feishu".to_owned()),
        trust_policy_ref: Some("trust://source/feishu".to_owned()),
        readiness_state: FeishuChannelReadinessState::Ready,
        reason_code: FeishuChannelReasonCode::ConfigReady,
        created_at: now,
        updated_at: now,
    };

    let check = FeishuChannelCheckEvidence {
        evidence_id: Uuid::new_v4().to_string(),
        adapter_id: config.adapter_id.clone(),
        state: FeishuChannelReadinessState::Ready,
        reason_code: FeishuChannelReasonCode::ConfigReady,
        transport: "http".to_owned(),
        endpoint_host_summary: "open.feishu.cn".to_owned(),
        credential_ref_summary: vec![
            "app_secret_ref:present".to_owned(),
            "verification_token_ref:present".to_owned(),
        ],
        trust_posture: "allowed".to_owned(),
        network_egress_posture: "allowed".to_owned(),
        redaction_marker: "secret_redacted".to_owned(),
        message: Some("production config refs present".to_owned()),
        checked_at: now,
    };
    let callback = FeishuCallbackEvidence {
        evidence_id: Uuid::new_v4().to_string(),
        adapter_id: config.adapter_id.clone(),
        state: FeishuChannelReadinessState::Blocked,
        reason_code: FeishuChannelReasonCode::CallbackInvalid,
        event_id_summary: "evt_***".to_owned(),
        payload_hash_summary: "sha256:abc".to_owned(),
        redaction_marker: "secret_redacted".to_owned(),
        message: Some("callback url missing https".to_owned()),
        observed_at: now,
    };

    let store = PlaceholderStore;
    assert_eq!(
        store.upsert_feishu_channel_config(config).await?.adapter_id,
        "feishu.production"
    );
    assert_eq!(
        store
            .record_feishu_channel_check_evidence(check)
            .await?
            .reason_code
            .as_str(),
        "channel.feishu.config.ready"
    );
    assert_eq!(
        store
            .record_feishu_callback_evidence(callback)
            .await?
            .reason_code
            .as_str(),
        "channel.feishu.callback.invalid"
    );

    Ok(())
}

#[tokio::test]
async fn feishu_callback_verifier_port_exposes_redaction_safe_contracts() -> anyhow::Result<()> {
    #[derive(Clone, Default)]
    struct PlaceholderVerifier;

    #[async_trait]
    impl FeishuCallbackVerifierPort for PlaceholderVerifier {
        async fn verify_and_normalize(
            &self,
            request: FeishuCallbackVerificationRequest,
        ) -> anyhow::Result<FeishuCallbackVerificationResult> {
            assert_eq!(request.adapter_id, "feishu.production");
            assert!(!request.raw_body.is_empty());
            assert!(request.headers.signature.is_none());
            Ok(FeishuCallbackVerificationResult {
                disposition: zen_agent_domain::FeishuCallbackHandlerDisposition::Rejected {
                    reason_code: FeishuChannelReasonCode::CallbackInvalid,
                    message: "invalid callback".to_owned(),
                },
                evidence: FeishuCallbackEvidence {
                    evidence_id: Uuid::new_v4().to_string(),
                    adapter_id: "feishu.production".to_owned(),
                    state: FeishuChannelReadinessState::Blocked,
                    reason_code: FeishuChannelReasonCode::CallbackInvalid,
                    event_id_summary: "evt:***missing".to_owned(),
                    payload_hash_summary:
                        "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
                            .to_owned(),
                    redaction_marker: "redacted:feishu-callback:v1".to_owned(),
                    message: Some("invalid callback".to_owned()),
                    observed_at: request.received_at,
                },
                receipt: None,
            })
        }
    }

    let now = OffsetDateTime::now_utc();
    let config = FeishuChannelConfig {
        app_id: None,
        tenant_key: None,
        config_id: FeishuChannelConfigId(Uuid::new_v4()),
        adapter_id: "feishu.production".to_owned(),
        tenant_key_summary: "tenant:***prod".to_owned(),
        app_id_summary: "cli_a***prod".to_owned(),
        app_secret_ref: "credential://channel/feishu/app-secret".to_owned(),
        verification_token_ref: "credential://channel/feishu/verification-token".to_owned(),
        encrypt_key_ref: None,
        encrypted_callback_enabled: false,
        bot_user_id_summary: "ou_***bot".to_owned(),
        base_url_host_summary: "open.feishu.cn".to_owned(),
        callback_public_url_summary: "https://agent.example.com/feishu/callback".to_owned(),
        event_mode: FeishuCallbackEventMode::CallbackHttp,
        enabled_event_types: vec!["im.message.receive_v1".to_owned()],
        allowed_chat_types: vec!["group".to_owned()],
        outbound_text_enabled: false,
        network_egress_policy_ref: None,
        trust_policy_ref: None,
        readiness_state: FeishuChannelReadinessState::Ready,
        reason_code: FeishuChannelReasonCode::ConfigReady,
        created_at: now,
        updated_at: now,
    };

    let result = PlaceholderVerifier
        .verify_and_normalize(FeishuCallbackVerificationRequest {
            adapter_id: "feishu.production".to_owned(),
            config,
            raw_body: br#"{"type":"event_callback"}"#.to_vec(),
            headers: FeishuCallbackHeaders::default(),
            received_at: now,
        })
        .await?;

    assert!(result.evidence.validate().is_ok());
    assert!(!result
        .evidence
        .payload_hash_summary
        .contains("event_callback"));
    assert!(result.receipt.is_none());
    Ok(())
}

#[tokio::test]
async fn feishu_delivery_port_exposes_transport_check_and_text_send_contracts() -> anyhow::Result<()>
{
    #[derive(Clone, Default)]
    struct PlaceholderFeishuOutbound;

    #[async_trait]
    impl FeishuOutboundTransportPort for PlaceholderFeishuOutbound {
        async fn check_transport(
            &self,
            request: FeishuTransportCheckRequest,
        ) -> anyhow::Result<FeishuTransportCheckResult> {
            assert_eq!(request.adapter_id, "feishu.production");
            assert_eq!(
                request.config.app_secret_ref,
                "credential://channel/feishu/app-secret"
            );
            Ok(FeishuTransportCheckResult {
                adapter_id: request.adapter_id,
                state: FeishuChannelReadinessState::Ready,
                reason_code: FeishuChannelReasonCode::DeliveryReady,
                endpoint_host_summary: "open.feishu.cn".to_owned(),
                credential_ref_summary: vec!["app secret ref:present".to_owned()],
                trust_posture: "allowed".to_owned(),
                network_egress_posture: "allowed".to_owned(),
                redaction_marker: "redacted:feishu-transport-check:v1".to_owned(),
                message: Some("transport check ready".to_owned()),
                checked_at: request.checked_at,
            })
        }

        async fn send_text(
            &self,
            request: FeishuSendTextRequest,
        ) -> anyhow::Result<FeishuSendTextResult> {
            assert_eq!(request.receive_id_type, "chat_id");
            assert_eq!(request.receive_id, "oc_fixture_chat");
            assert_eq!(request.text, "hello from zen");
            Ok(FeishuSendTextResult {
                adapter_id: request.adapter_id,
                state: FeishuChannelReadinessState::Ready,
                reason_code: FeishuChannelReasonCode::DeliveryReady,
                retryable: false,
                provider_message_id_summary: Some("om:***sent".to_owned()),
                adapter_payload_hash:
                    "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
                        .to_owned(),
                redaction_marker: "redacted:feishu-send-text:v1".to_owned(),
                message: Some("message accepted".to_owned()),
            })
        }
    }

    fn assert_port<T: FeishuOutboundTransportPort>() {}
    assert_port::<PlaceholderFeishuOutbound>();

    let now = OffsetDateTime::now_utc();
    let transport = PlaceholderFeishuOutbound;
    let config = FeishuChannelConfig {
        app_id: None,
        tenant_key: None,
        config_id: FeishuChannelConfigId(Uuid::new_v4()),
        adapter_id: "feishu.production".to_owned(),
        tenant_key_summary: "tenant:***prod".to_owned(),
        app_id_summary: "cli_a***prod".to_owned(),
        app_secret_ref: "credential://channel/feishu/app-secret".to_owned(),
        verification_token_ref: "credential://channel/feishu/verification-token".to_owned(),
        encrypt_key_ref: None,
        encrypted_callback_enabled: false,
        bot_user_id_summary: "ou_***bot".to_owned(),
        base_url_host_summary: "open.feishu.cn".to_owned(),
        callback_public_url_summary: "https://agent.example.com/feishu/callback".to_owned(),
        event_mode: FeishuCallbackEventMode::CallbackHttp,
        enabled_event_types: vec!["im.message.receive_v1".to_owned()],
        allowed_chat_types: vec!["group".to_owned()],
        outbound_text_enabled: true,
        network_egress_policy_ref: Some("trust://egress/feishu".to_owned()),
        trust_policy_ref: Some("trust://source/feishu".to_owned()),
        readiness_state: FeishuChannelReadinessState::Ready,
        reason_code: FeishuChannelReasonCode::ConfigReady,
        created_at: now,
        updated_at: now,
    };

    let check = transport
        .check_transport(FeishuTransportCheckRequest {
            adapter_id: "feishu.production".to_owned(),
            config: config.clone(),
            checked_at: now,
            timeout_ms: 1_000,
        })
        .await?;
    assert_eq!(check.reason_code.as_str(), "channel.feishu.delivery.ready");
    assert!(!serde_json::to_string(&check)?.contains("plain-secret"));

    let sent = transport
        .send_text(FeishuSendTextRequest {
            adapter_id: "feishu.production".to_owned(),
            config,
            receive_id_type: "chat_id".to_owned(),
            receive_id: "oc_fixture_chat".to_owned(),
            text: "hello from zen".to_owned(),
            timeout_ms: 1_000,
        })
        .await?;
    assert!(sent.adapter_payload_hash.starts_with("sha256:"));
    assert_eq!(
        sent.provider_message_id_summary.as_deref(),
        Some("om:***sent")
    );
    Ok(())
}

#[tokio::test]
async fn channel_worker_lease_port_contract_acquires_and_records_tick() -> anyhow::Result<()> {
    use std::sync::{Arc, Mutex};
    use zen_agent_domain::{ChannelDeliveryWorkerLeaseRecord, CHANNEL_DELIVERY_WORKER_LEASE_NAME};

    #[derive(Default)]
    struct MemoryLease {
        record: Arc<Mutex<Option<ChannelDeliveryWorkerLeaseRecord>>>,
    }

    #[async_trait]
    impl ChannelWorkerLeasePort for MemoryLease {
        async fn acquire_or_renew_channel_delivery_worker_lease(
            &self,
            request: ChannelWorkerLeaseAcquireRequest,
        ) -> anyhow::Result<ChannelWorkerLeaseAcquireResult> {
            let mut guard = self.record.lock().expect("lease lock");
            let now = request.now;
            let record = ChannelDeliveryWorkerLeaseRecord {
                lease_name: request.lease_name,
                holder_id: request.holder_id,
                acquired_at: now,
                heartbeat_at: now,
                expires_at: now + request.ttl,
                last_tick_started_at: None,
                last_tick_finished_at: None,
                last_tick_result_summary: None,
            };
            record.validate()?;
            *guard = Some(record.clone());
            Ok(ChannelWorkerLeaseAcquireResult {
                acquired: true,
                record: Some(record),
                contention_state: "held_by_current_process".to_owned(),
                backoff_reason: None,
            })
        }

        async fn release_channel_delivery_worker_lease(
            &self,
            lease_name: &str,
            holder_id: &str,
            _now: OffsetDateTime,
        ) -> anyhow::Result<()> {
            let mut guard = self.record.lock().expect("lease lock");
            if guard.as_ref().is_some_and(|record| {
                record.lease_name == lease_name && record.holder_id == holder_id
            }) {
                *guard = None;
            }
            Ok(())
        }

        async fn record_channel_delivery_worker_tick(
            &self,
            request: ChannelWorkerLeaseTickRecordRequest,
        ) -> anyhow::Result<Option<ChannelDeliveryWorkerLeaseRecord>> {
            let mut guard = self.record.lock().expect("lease lock");
            let Some(record) = guard.as_mut() else {
                return Ok(None);
            };
            if record.lease_name != request.lease_name || record.holder_id != request.holder_id {
                return Ok(None);
            }
            record.last_tick_started_at = Some(request.started_at);
            record.last_tick_finished_at = Some(request.finished_at);
            record.last_tick_result_summary = Some(request.result_summary);
            record.validate()?;
            Ok(Some(record.clone()))
        }

        async fn get_channel_delivery_worker_lease(
            &self,
            lease_name: &str,
        ) -> anyhow::Result<Option<ChannelDeliveryWorkerLeaseRecord>> {
            Ok(self
                .record
                .lock()
                .expect("lease lock")
                .clone()
                .filter(|record| record.lease_name == lease_name))
        }
    }

    let lease = MemoryLease::default();
    let now = OffsetDateTime::now_utc();
    let acquired = lease
        .acquire_or_renew_channel_delivery_worker_lease(ChannelWorkerLeaseAcquireRequest {
            lease_name: CHANNEL_DELIVERY_WORKER_LEASE_NAME.to_owned(),
            holder_id: "worker-contract-1".to_owned(),
            now,
            ttl: time::Duration::seconds(30),
        })
        .await?;
    assert!(acquired.acquired);
    assert_eq!(acquired.contention_state, "held_by_current_process");

    let recorded = lease
        .record_channel_delivery_worker_tick(ChannelWorkerLeaseTickRecordRequest {
            lease_name: CHANNEL_DELIVERY_WORKER_LEASE_NAME.to_owned(),
            holder_id: "worker-contract-1".to_owned(),
            started_at: now,
            finished_at: now + time::Duration::seconds(1),
            result_summary: "processed=1 sent=1 retry_scheduled=0 degraded=0 failed=0".to_owned(),
        })
        .await?
        .expect("tick record");
    assert_eq!(
        recorded.last_tick_result_summary.as_deref(),
        Some("processed=1 sent=1 retry_scheduled=0 degraded=0 failed=0")
    );
    Ok(())
}
