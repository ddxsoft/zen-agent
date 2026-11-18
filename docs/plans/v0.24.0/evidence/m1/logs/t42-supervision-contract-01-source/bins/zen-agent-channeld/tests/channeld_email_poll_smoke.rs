use async_trait::async_trait;
use std::sync::{Arc, Mutex};
use zen_agent_channeld::config::EmailPollConfig;
use zen_agent_channeld::email_poll::{
    build_submit_ingress_request, load_checkpoint, persist_checkpoint, poll_email_once,
    EmailPollCheckpoint, UnifiedIngressSubmitter,
};
use zen_agent_channeld::registry::build_channeld_channel_registry;
use zen_agent_client::{
    ChannelIngressSubmitSnapshot, IngressKind, UnifiedIngressRequest, UnifiedIngressResult,
    UnifiedIngressSnapshot,
};
use zen_agent_ports::{
    ChannelCheckHandle, ChannelInboundHandle, ChannelOutboundHandle, ChannelStreamCapability,
    ChannelStreamHandle, ChannelTransportPort, ChannelTransportRegistryDiagnostic,
    ChannelTransportRegistryPort, NormalizedChannelInbound, OutboundChannelMessage,
    TransportPollBatch, TransportSendOutcome, TransportTestResult,
};

#[derive(Default)]
struct TwoMessageTransport;

#[async_trait]
impl ChannelTransportPort for TwoMessageTransport {
    async fn test_transport(&self) -> anyhow::Result<TransportTestResult> {
        unreachable!("poll test does not check transport readiness")
    }

    async fn poll_inbound(&self, cursor: Option<String>) -> anyhow::Result<TransportPollBatch> {
        Ok(TransportPollBatch {
            adapter_id: "email.default".to_owned(),
            cursor,
            next_cursor: Some("mail-3".to_owned()),
            messages: ["mail-1", "mail-2"]
                .into_iter()
                .map(|id| NormalizedChannelInbound {
                    external_message_id: id.to_owned(),
                    external_thread_id: "thread-partial-batch".to_owned(),
                    external_user_id: "sender@example.test".to_owned(),
                    text: format!("body for {id}"),
                    attachments_json: "[]".to_owned(),
                })
                .collect(),
            degraded_reason: None,
        })
    }

    async fn send_outbound(
        &self,
        _message: OutboundChannelMessage,
    ) -> anyhow::Result<TransportSendOutcome> {
        unreachable!("poll test does not send outbound messages")
    }
}

struct TwoMessageRegistry {
    delegate: zen_agent_channel_composition::ChannelTransportRegistry,
    transport: Arc<dyn ChannelTransportPort>,
}

#[async_trait]
impl ChannelTransportRegistryPort for TwoMessageRegistry {
    async fn resolve_adapter(
        &self,
        adapter_id: &str,
    ) -> anyhow::Result<Arc<dyn zen_agent_ports::ChannelAdapterPort>> {
        self.delegate.resolve_adapter(adapter_id).await
    }

    async fn resolve_inbound_transport(
        &self,
        _adapter_id: &str,
    ) -> anyhow::Result<Option<ChannelInboundHandle>> {
        Ok(Some(ChannelInboundHandle::ChannelTransport(
            self.transport.clone(),
        )))
    }

    async fn resolve_outbound_transport(
        &self,
        adapter_id: &str,
    ) -> anyhow::Result<Option<ChannelOutboundHandle>> {
        self.delegate.resolve_outbound_transport(adapter_id).await
    }

    async fn resolve_check_transport(
        &self,
        adapter_id: &str,
    ) -> anyhow::Result<Option<ChannelCheckHandle>> {
        self.delegate.resolve_check_transport(adapter_id).await
    }

    async fn resolve_stream_transport(
        &self,
        adapter_id: &str,
    ) -> anyhow::Result<Option<ChannelStreamHandle>> {
        self.delegate.resolve_stream_transport(adapter_id).await
    }

    async fn stream_capability(&self, adapter_id: &str) -> anyhow::Result<ChannelStreamCapability> {
        self.delegate.stream_capability(adapter_id).await
    }

    async fn diagnose_adapter(
        &self,
        adapter_id: &str,
    ) -> anyhow::Result<ChannelTransportRegistryDiagnostic> {
        self.delegate.diagnose_adapter(adapter_id).await
    }
}

#[derive(Default)]
struct ScriptedSubmitter {
    requests: Arc<Mutex<Vec<UnifiedIngressRequest>>>,
    fail_after: Option<usize>,
}

#[async_trait]
impl UnifiedIngressSubmitter for ScriptedSubmitter {
    async fn submit_ingress(
        &mut self,
        request: UnifiedIngressRequest,
    ) -> anyhow::Result<UnifiedIngressSnapshot> {
        let mut requests = self.requests.lock().unwrap();
        if self.fail_after.is_some_and(|limit| requests.len() >= limit) {
            return Err(anyhow::anyhow!("transport error: service unavailable"));
        }
        let adapter_id = request.adapter_id.clone();
        requests.push(request);
        Ok(UnifiedIngressSnapshot {
            ingress_kind: IngressKind::Channel,
            adapter_id,
            result: UnifiedIngressResult::Channel(ChannelIngressSubmitSnapshot {
                session_id: "session-1".to_owned(),
                task_id: "task-1".to_owned(),
                task_lifecycle_state: "PENDING".to_owned(),
                created_session: true,
                duplicate_ingress: false,
                binding_state: "APPROVED".to_owned(),
                binding_decision_id: "decision-1".to_owned(),
                ingress_diagnostic_id: "ingress-1".to_owned(),
                duplicate_reason: String::new(),
            }),
        })
    }
}
#[tokio::test]
async fn email_poll_builds_submit_ingress_from_registry_message() -> anyhow::Result<()> {
    let registry = build_channeld_channel_registry();
    let inbound = registry
        .resolve_inbound_transport("email.default")
        .await?
        .expect("email inbound");
    let ChannelInboundHandle::ChannelTransport(transport) = inbound;
    let batch = transport.poll_inbound(None).await?;
    let request = build_submit_ingress_request("email.default", &batch.messages[0]);

    assert_eq!(request.ingress_kind, IngressKind::Channel);
    assert_eq!(request.adapter_id, "email.default");
    assert_eq!(
        request.external_message_id.as_deref(),
        Some("fixture-mail-1")
    );
    assert_eq!(request.external_thread_id, "subject:v0.5.2-pilot");
    assert_eq!(
        request.external_user_id.as_deref(),
        Some("pilot@example.com")
    );
    assert_eq!(request.text, "hello from fixture email transport");
    assert_eq!(request.attachments_json.as_deref(), Some("[]"));
    assert!(request.skill_names.is_empty());
    Ok(())
}

#[tokio::test]
async fn email_poll_advances_checkpoint_after_batch_accept() -> anyhow::Result<()> {
    let registry = build_channeld_channel_registry();
    let config = EmailPollConfig {
        enabled: true,
        adapter_id: "email.default".to_owned(),
        interval_ms: 5_000,
        batch_limit: 20,
        checkpoint_path: None,
    };
    let mut checkpoint = EmailPollCheckpoint::default();
    let mut submitter = ScriptedSubmitter::default();

    let outcome = poll_email_once(&config, &registry, &mut checkpoint, &mut submitter).await?;

    assert_eq!(outcome.polled_messages, 1);
    assert_eq!(outcome.accepted_messages, 1);
    assert_eq!(checkpoint.cursor.as_deref(), Some("fixture-mail-2"));
    Ok(())
}

#[tokio::test]
async fn email_poll_does_not_advance_checkpoint_when_service_unavailable() -> anyhow::Result<()> {
    let registry = build_channeld_channel_registry();
    let config = EmailPollConfig {
        enabled: true,
        adapter_id: "email.default".to_owned(),
        interval_ms: 5_000,
        batch_limit: 20,
        checkpoint_path: None,
    };
    let mut checkpoint = EmailPollCheckpoint::default();
    let mut submitter = ScriptedSubmitter {
        fail_after: Some(0),
        ..Default::default()
    };

    let error = poll_email_once(&config, &registry, &mut checkpoint, &mut submitter)
        .await
        .expect_err("service failure should stop checkpoint advance");

    assert!(error.to_string().contains("service unavailable"));
    assert!(checkpoint.cursor.is_none());
    Ok(())
}

#[tokio::test]
async fn email_poll_does_not_advance_checkpoint_on_partial_batch_failure() -> anyhow::Result<()> {
    let registry = TwoMessageRegistry {
        delegate: build_channeld_channel_registry(),
        transport: Arc::new(TwoMessageTransport),
    };
    let config = EmailPollConfig {
        enabled: true,
        adapter_id: "email.default".to_owned(),
        interval_ms: 5_000,
        batch_limit: 20,
        checkpoint_path: None,
    };
    let mut checkpoint = EmailPollCheckpoint::default();
    let mut submitter = ScriptedSubmitter {
        fail_after: Some(1),
        ..Default::default()
    };

    let _ = poll_email_once(&config, &registry, &mut checkpoint, &mut submitter)
        .await
        .expect_err("partial failure keeps cursor unchanged");

    assert!(checkpoint.cursor.is_none());
    assert_eq!(submitter.requests.lock().unwrap().len(), 1);

    let mut retry = ScriptedSubmitter::default();
    poll_email_once(&config, &registry, &mut checkpoint, &mut retry).await?;
    let identities: Vec<_> = retry
        .requests
        .lock()
        .unwrap()
        .iter()
        .map(|request| request.external_message_id.clone().unwrap())
        .collect();
    assert_eq!(identities, ["mail-1", "mail-2"]);
    assert_eq!(checkpoint.cursor.as_deref(), Some("mail-3"));
    Ok(())
}

#[test]
fn email_poll_resumes_from_checkpoint_file_when_configured() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("email.cursor");
    let path_text = path.to_string_lossy().to_string();

    persist_checkpoint(
        Some(&path_text),
        &EmailPollCheckpoint {
            cursor: Some("fixture-mail-2".to_owned()),
        },
    )?;
    let checkpoint = load_checkpoint(Some(&path_text))?;

    assert_eq!(checkpoint.cursor.as_deref(), Some("fixture-mail-2"));
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn email_poll_loop_runs_until_shutdown_without_advancing_failed_checkpoint(
) -> anyhow::Result<()> {
    let registry = build_channeld_channel_registry();
    let config = EmailPollConfig {
        enabled: true,
        adapter_id: "email.default".to_owned(),
        interval_ms: 50,
        batch_limit: 20,
        checkpoint_path: None,
    };
    let submitter = ScriptedSubmitter {
        fail_after: Some(0),
        ..Default::default()
    };

    let outcome = zen_agent_channeld::email_poll::run_email_poll_loop(
        config,
        registry,
        submitter,
        tokio::time::sleep(std::time::Duration::from_millis(125)),
    )
    .await?;

    assert!(!outcome.checkpoint_advanced);
    assert!(!outcome.retryable);
    assert_eq!(outcome.reason_code, "channeld.email_poll.shutdown");
    Ok(())
}

#[tokio::test]
async fn email_retry_reuses_provider_message_identity() -> anyhow::Result<()> {
    let registry = build_channeld_channel_registry();
    let config = EmailPollConfig {
        enabled: true,
        adapter_id: "email.default".to_owned(),
        interval_ms: 5_000,
        batch_limit: 20,
        checkpoint_path: None,
    };
    let mut checkpoint = EmailPollCheckpoint::default();
    let mut failed = ScriptedSubmitter {
        fail_after: Some(0),
        ..Default::default()
    };
    poll_email_once(&config, &registry, &mut checkpoint, &mut failed)
        .await
        .expect_err("first delivery fails");
    assert!(checkpoint.cursor.is_none());

    let mut retry = ScriptedSubmitter::default();
    poll_email_once(&config, &registry, &mut checkpoint, &mut retry).await?;
    let requests = retry.requests.lock().unwrap();
    assert_eq!(
        requests[0].external_message_id.as_deref(),
        Some("fixture-mail-1")
    );
    Ok(())
}
