use anyhow::Result;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    BudgetEvidenceWire, CalibrationEvidenceWire, ContextControlEvidenceWireV2,
    FrontierEvidenceWire, ReductionEvidenceWire, RuntimeEventId, RuntimeEventKind,
    RuntimeEventRecord, SemanticFoldEvidenceWire, SessionId,
};
use zen_agent_ports::RuntimeEventStorePort;
use zen_agent_proto::control::{
    diagnostics_control_client::DiagnosticsControlClient,
    health_control_client::HealthControlClient, session_control_client::SessionControlClient,
    GetSessionDiagnosticsRequest, HealthCheckRequest, StartSessionRequest, SubmitPromptRequest,
};

#[test]
fn pure_mapper_preserves_evaluation_shape_and_future_reduction_stage() {
    let wire = ContextControlEvidenceWireV2 {
        schema_revision: 2,
        budget: Some(BudgetEvidenceWire {
            section_schema_revision: Some(1),
            final_guard_evaluation: Some("not_evaluated".to_owned()),
            ..Default::default()
        }),
        reduction: Some(ReductionEvidenceWire {
            section_schema_revision: Some(1),
            applied_stages: vec!["future_reduction_stage".to_owned()],
            final_guard_evaluation: Some("not_evaluated".to_owned()),
            ..Default::default()
        }),
        calibration: Some(CalibrationEvidenceWire {
            section_schema_revision: Some(1),
            evaluation: Some("not_evaluated".to_owned()),
            ..Default::default()
        }),
        frontier: Some(FrontierEvidenceWire {
            section_schema_revision: Some(1),
            semantic_fold: Some(SemanticFoldEvidenceWire {
                evaluation: Some("evaluated".to_owned()),
                mode: Some("canary".to_owned()),
                attempt_state: Some("succeeded".to_owned()),
                outbound_digest_sha256: Some(
                    "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_owned(),
                ),
                outbound_policy_decision: Some("allow".to_owned()),
                outbound_policy_revision: Some(1),
                outbound_data_classes: vec!["shareable_fact".to_owned()],
                summary_bytes: Some(512),
                summary_units: Some(128),
                input_tokens: Some(256),
                output_tokens: Some(64),
                total_tokens: Some(320),
                estimated_cost_micros: Some(500),
                cost_state: Some("estimated".to_owned()),
                latency_micros: Some(100_000),
                ..Default::default()
            }),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mapped = zen_agent_service::grpc::map_context_control_evidence_v2(&wire);
    let budget = mapped.budget.expect("budget");
    assert_eq!(budget.final_guard_evaluation, "not_evaluated");
    assert_eq!(budget.provider_call_allowed, None);
    assert!(budget.final_guard_state.is_empty());
    let calibration = mapped.calibration.expect("calibration");
    assert_eq!(calibration.evaluation, "not_evaluated");
    assert!(calibration.provider_id.is_empty());
    assert_eq!(
        mapped.reduction.expect("reduction").applied_stages,
        vec!["future_reduction_stage"]
    );
    let semantic = mapped
        .frontier
        .expect("frontier")
        .semantic_fold
        .expect("semantic fold");
    assert_eq!(semantic.attempt_state, "succeeded");
    assert_eq!(semantic.outbound_data_classes, ["shareable_fact"]);
    assert_eq!(semantic.total_tokens, Some(320));
}

#[test]
fn pure_mapper_bounds_unknown_semantic_strings_and_leakage() {
    let marker = "Bearer eyJhbGciOiJIUzI1NiJ9.secret";
    let corpus: serde_json::Value = serde_json::from_str(include_str!(
        "../../../scripts/fixtures/v0192-m4-context-evidence-safety-corpus.json"
    ))
    .unwrap();
    let corpus_inputs = corpus
        .as_array()
        .unwrap()
        .iter()
        .map(|case| case["input"].as_str().unwrap().to_owned())
        .collect::<Vec<_>>();
    let wire = ContextControlEvidenceWireV2 {
        schema_revision: 2,
        frontier: Some(FrontierEvidenceWire {
            semantic_fold: Some(SemanticFoldEvidenceWire {
                evaluation: Some(marker.to_owned()),
                mode: Some(marker.to_owned()),
                attempt_state: Some(marker.to_owned()),
                fallback_reason: Some(marker.to_owned()),
                outbound_digest_sha256: Some(marker.to_owned()),
                outbound_policy_decision: Some(marker.to_owned()),
                outbound_data_classes: corpus_inputs.clone(),
                cost_state: Some(marker.to_owned()),
                ..Default::default()
            }),
            ..Default::default()
        }),
        ..Default::default()
    };
    let encoded = format!(
        "{:?}",
        zen_agent_service::grpc::map_context_control_evidence_v2(&wire)
    );
    assert!(!encoded.contains(marker));
    for input in corpus_inputs {
        assert!(!encoded.contains(&input), "leaked safety corpus input");
    }
    assert!(encoded.contains("unknown"));
}

#[tokio::test]
async fn grpc_diagnostics_exposes_attempt_v2_and_degrades_malformed_optional_v2() -> Result<()> {
    let (endpoint, config, shutdown, server) = spawn_service().await?;
    let session_id = start_and_submit(&endpoint, "gRPC evidence attempt").await?;
    let mut diagnostics = DiagnosticsControlClient::connect(endpoint.clone()).await?;
    let reply = diagnostics
        .get_session_diagnostics(GetSessionDiagnosticsRequest {
            session_id,
            after_sequence_no: 0,
            limit: 100,
        })
        .await?
        .into_inner();
    assert_eq!(reply.context_evidence_authority_source, "v2_section");
    assert!(reply.context_evidence_degraded_reason.is_empty());
    let evidence = reply.context_control_evidence_v2.expect("attempt V2");
    assert_eq!(evidence.schema_revision, 2);
    let guard = evidence.budget.expect("attempt budget");
    assert_eq!(guard.final_guard_evaluation, "evaluated");
    assert_eq!(guard.provider_call_allowed, Some(true));
    let calibration = evidence.calibration.expect("attempt calibration");
    assert_eq!(calibration.evaluation, "evaluated");
    assert!(!calibration.provider_id.is_empty());
    assert_eq!(calibration.provider_id, reply.active_provider);

    let malformed_session = start_session(&endpoint).await?;
    let store = SqliteRuntimeStateStore::connect(&config.database_url).await?;
    let domain_session = SessionId(Uuid::parse_str(&malformed_session)?);
    let events = store.list_session_events_after(&domain_session, 0).await?;
    let next_sequence_no = events.last().map_or(1, |event| event.sequence_no + 1);
    store
        .append_event(RuntimeEventRecord {
            event_id: RuntimeEventId(Uuid::new_v4()),
            session_id: domain_session,
            sequence_no: next_sequence_no,
            event_kind: RuntimeEventKind::ModelCallStarted,
            payload_json: serde_json::json!({
                "task_id": "legacy-task",
                "provider": "legacy-provider",
                "model": "legacy-model",
                "context_request_source": "legacy",
                "context_policy_source": "release_default",
                "context_control_evidence_v2": {
                    "schema_revision": 2,
                    "calibration": "wrong-type"
                }
            })
            .to_string(),
            recorded_at: time::OffsetDateTime::now_utc(),
        })
        .await?;
    drop(store);

    let degraded = diagnostics
        .get_session_diagnostics(GetSessionDiagnosticsRequest {
            session_id: malformed_session,
            after_sequence_no: 0,
            limit: 100,
        })
        .await?
        .into_inner();
    assert!(degraded.context_control_evidence_v2.is_none());
    assert_eq!(
        degraded.context_evidence_authority_source,
        "legacy_flat_fallback"
    );
    assert_eq!(
        degraded.context_evidence_degraded_reason,
        "context_evidence_projection_degraded"
    );
    assert_eq!(degraded.active_provider, "legacy-provider");
    assert_eq!(degraded.active_model, "legacy-model");

    let _ = shutdown.send(());
    server.await??;
    Ok(())
}

async fn spawn_service() -> Result<(
    String,
    zen_agent_service::config::ResolvedServiceConfig,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<Result<()>>,
)> {
    let root = std::env::temp_dir().join(format!("zen-agent-m4-grpc-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&root)?;
    let layout = zen_agent_core::initialize_workspace_local_profile(&root)?;
    for (name, description) in [
        ("safe-execution", "Keep execution bounded."),
        ("workspace-research", "Use workspace evidence."),
    ] {
        std::fs::write(
            layout
                .profile_dir
                .join("skills")
                .join(format!("{name}.json")),
            serde_json::json!({
                "name": format!("skill.{name}"),
                "description": description,
                "access_mode": "PromptContext",
                "context_blocks": [{"title": format!("skill.{name}"), "content": description}],
                "may_be_runtime_owner": false
            })
            .to_string(),
        )?;
    }
    let mut config = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;
    config.scheduler.enabled = false;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("http://{}", listener.local_addr()?);
    let (shutdown_tx, shutdown_rx) = oneshot::channel();
    let server_config = config.clone();
    let task = tokio::spawn(async move {
        zen_agent_service::run_with_listener_config_shutdown(listener, server_config, async move {
            let _ = shutdown_rx.await;
        })
        .await
    });
    for _ in 0..40 {
        if let Ok(mut client) = HealthControlClient::connect(endpoint.clone()).await {
            if client.check(HealthCheckRequest {}).await.is_ok() {
                return Ok((endpoint, config, shutdown_tx, task));
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    anyhow::bail!("gRPC test server did not become healthy")
}

async fn start_session(endpoint: &str) -> Result<String> {
    let mut client = SessionControlClient::connect(endpoint.to_owned()).await?;
    Ok(client
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner()
        .session_id)
}

async fn start_and_submit(endpoint: &str, prompt: &str) -> Result<String> {
    let session_id = start_session(endpoint).await?;
    let mut client = SessionControlClient::connect(endpoint.to_owned()).await?;
    client
        .submit_prompt(SubmitPromptRequest {
            session_id: session_id.clone(),
            prompt_text: prompt.to_owned(),
            skill_names: Vec::new(),
            turn_id: String::new(),
        })
        .await?;
    Ok(session_id)
}
