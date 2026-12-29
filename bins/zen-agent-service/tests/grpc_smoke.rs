#[path = "support/fixture_database.rs"]
mod fixture_database;
use fixture_database::fixture_database_url;
use anyhow::Result;
use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use ed25519_dalek::{Signer, SigningKey};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex, MutexGuard,
};
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use uuid::Uuid;
use zen_agent_app::{
    build_bootstrap_workspace, ChannelBindingReviewRequest, ChannelIngressRequest,
    RuntimeTestBuilder,
};
use zen_agent_domain::{
    ApprovalRequiredPayload, ChatCompletionOutcome,
    ChatCompletionRequest, ChatCompletionResult, ContextReductionPolicy,
    McpOAuthDeviceAuthorizationJob, McpOAuthDeviceAuthorizationJobId, McpOAuthGrantPolicy,
    McpOAuthMetadata, McpOAuthMetadataInput, McpOAuthRegistration, McpOAuthRegistrationInput,
    McpServerId, McpTransport, MemoryArchivistMode, MemoryArchivistPreset,
    MemoryArchivistThresholds, MemoryArchivistTrigger, MemoryDepositionCandidate,
    MemoryDepositionKind, MemoryDepositionPolicy, MemoryDepositionSource, MemoryDepositionState,
    MemoryId, MemoryImportanceSignal, MemoryImportanceTag, MemoryScope, ModelMessage,
};
use zen_agent_ports::{
    ChatModelCapabilityMetadata, ChatModelPort,
    McpOAuthDeviceAuthorizationStorePort, McpOAuthMetadataRecord, ReductionMetricsStorePort,
};
use zen_agent_proto::control::{
    approval_control_client::ApprovalControlClient, channel_control_client::ChannelControlClient,
    compatibility_control_client::CompatibilityControlClient,
    diagnostics_control_client::DiagnosticsControlClient,
    extension_control_client::ExtensionControlClient, health_control_client::HealthControlClient,
    knowledge_control_client::KnowledgeControlClient,
    learning_intent_control_client::LearningIntentControlClient,
    memory_evidence_control_client::MemoryEvidenceControlClient,
    profile_control_client::ProfileControlClient, provider_control_client::ProviderControlClient,
    runtime_control_client::RuntimeControlClient, scheduler_control_client::SchedulerControlClient,
    session_control_client::SessionControlClient, skill_control_client::SkillControlClient,
    task_control_client::TaskControlClient, ActivateSkillVersionRequest,
    ApplyMcpRegistryDraftRequest, ApplyRecoverStaleSchedulerWorkRequest, ApprovalScopeValue,
    BootstrapManagedRuntimeRequest, CancelChildTaskRequest, CancelTaskRequest,
    CancelTurnOutcome as ProtoCancelTurnOutcome, CancelTurnRequest, CheckKnowledgeBackendRequest,
    CommitMemoryImportanceRequest, CompleteMcpPkceAuthorizationRequest,
    CreateDelegatedTaskPlanRequest, DisableProfileFactRequest, ExplainProfileFactRequest,
    ExplainSkillCatalogRequest, ExplainSkillPackageRequest, ExportSkillPackageRequest,
    GetAggregatedDiagnosticsRequest, GetCanaryPromotionAssessmentRequest,
    GetChannelDeliveryWorkerStatusRequest, GetMcpAuthorizationStatusRequest,
    GetMemoryQualityRequest, GetProfileFactRequest, GetProviderStatusRequest, GetReadinessRequest,
    GetSchedulerStatusRequest, GetSessionDiagnosticsRequest, GetSessionRequest,
    GetSessionShellRequest, GetSessionTranscriptRequest, GetTaskDiagnosticsRequest,
    GetTaskGraphRequest, GetTaskRequest, GetVersionRequest, GetWorkspaceReductionMetricsRequest,
    HealthCheckRequest, ImportSkillCandidateRequest, ImportSkillPackageRequest,
    InspectExecutableSourceLifecycleRequest, InspectKnowledgeBackendRequest,
    InspectMcpServerRequest, InspectRemoteCatalogEntryRequest, InspectRemoteRegistryRequest,
    InspectSchedulerWorkRequest, InspectSkillPackageRequest, InterruptSessionRequest,
    ListCanaryPromotionAssessmentsRequest, ListExtensionsRequest,
    ListExternalSourceTrustPoliciesRequest, ListKnowledgeBackendsRequest,
    ListLearningIntentsRequest, ListManagedRuntimesRequest, ListMcpServersRequest,
    ListMemoryEvidenceRequest, ListMemoryImportanceRequest, ListProfileFactsRequest,
    ListRememberedApprovalsRequest, ListRemoteCatalogEntriesRequest, ListRemoteRegistriesRequest,
    ListRemoteRegistryStagedProposalsRequest, ListSchedulerQueueRequest, ListSessionsRequest,
    ListSkillCandidatesRequest, ListSkillCatalogRequest, ListSkillPackagesRequest,
    ListSkillRegistryEntriesRequest, ListTaskGraphsRequest, ListTasksRequest,
    McpAuthorizationGrantIntent, McpServerAuthorizationStartSnapshot,
    OverrideMemoryImportanceRequest, PollChannelTransportRequest, RecallMemoryOnDemandRequest,
    RecommendSkillsRequest, RecordCanaryPromotionAssessmentRequest, ReductionMetricsRollupKey,
    RefreshRemoteRegistryRequest, ResetProfileFactsRequest, RespondApprovalRequest,
    ResumeParentFromTaskGraphRequest, ResumeSessionRequest, RetrySchedulerWorkRequest,
    ReviewDelegatedTaskPlanRequest, ReviewLearningIntentRequest, ReviewRemoteCatalogEntryRequest,
    ReviewSkillCandidateRequest, RevokeMcpAuthorizationRequest, RevokeRememberedApprovalRequest,
    RollbackSkillRegistryEntryRequest, RouteLearningIntentRequest, SchedulerExecutionState,
    SchedulerExecutionStateValue, SchedulerWorkRef, SearchKnowledgeRequest,
    SetExecutableSourceLifecycleRequest, SetMcpServerEnabledRequest, SetSkillPackageStateRequest,
    StartMcpAuthorizationRequest, StartSessionRequest, SubmitChannelIngressRequest,
    SubmitGatewayPromptRequest, SubmitPromptRequest, TestChannelTransportRequest,
    TickChannelDeliveryRequest, TickChannelTransportDeliveryRequest,
    UpsertExternalSourceTrustPolicyRequest, ViewSkillPackageFileRequest,
    WaitForMcpPkceCallbackRequest, WatchSessionEventsRequest, WatchTaskEventsRequest,
};

use zen_agent_proto::control::{submit_ingress_reply, SubmitIngressRequest};

static ENV_LOCK: Mutex<()> = Mutex::new(());

#[tokio::test]
async fn grpc_knowledge_control_is_standalone_bounded_and_redacted() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut client = KnowledgeControlClient::connect(endpoint).await?;

    let listed = client
        .list_knowledge_backends(ListKnowledgeBackendsRequest {})
        .await?
        .into_inner();
    assert!(listed.backends.is_empty());

    let missing = client
        .inspect_knowledge_backend(InspectKnowledgeBackendRequest {
            backend_id: "unknown".to_owned(),
        })
        .await
        .expect_err("unknown backend must be hidden");
    assert_eq!(missing.code(), tonic::Code::NotFound);
    assert_eq!(missing.message(), "knowledge.backend.not_found");

    let invalid = client
        .search_knowledge(SearchKnowledgeRequest {
            query_text: String::new(),
            backend_ids: Vec::new(),
            source_ids: Vec::new(),
            metadata_filter: Default::default(),
            top_k: 8,
            token_budget: 1_024,
            timeout_ms: 500,
        })
        .await
        .expect_err("empty query must be invalid");
    assert_eq!(invalid.code(), tonic::Code::InvalidArgument);
    assert!(!invalid.message().contains("credential"));
    assert!(!invalid.message().contains("raw-secret"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_knowledge_control_lists_checks_and_searches_configured_filesystem() -> Result<()> {
    let temp_root =
        std::env::temp_dir().join(format!("zen-agent-grpc-knowledge-{}", Uuid::new_v4()));
    std::fs::create_dir_all(temp_root.join("docs"))?;
    std::fs::write(
        temp_root.join("docs").join("guide.md"),
        "# Bounded Guide\nA bounded knowledge answer.",
    )?;
    let layout = zen_agent_core::initialize_workspace_local_profile(&temp_root)?;
    seed_default_skill_descriptors(&layout)?;
    let knowledge_dir = temp_root.join(".zen-agent").join("knowledge");
    std::fs::create_dir_all(&knowledge_dir)?;
    std::fs::write(
        knowledge_dir.join("docs.toml"),
        r#"
backend_id = "workspace-docs"
display_name = "Workspace Docs"
adapter_kind = "filesystem"
root = "docs"
enabled = true
required = false
prompt_retrieval = "disabled"
"#,
    )?;
    let (endpoint, shutdown_tx, server_task) = spawn_profile_service(&layout.profile_dir).await?;
    let mut client = KnowledgeControlClient::connect(endpoint).await?;

    let listed = client
        .list_knowledge_backends(ListKnowledgeBackendsRequest {})
        .await?
        .into_inner();
    assert_eq!(listed.backends.len(), 1);
    assert_eq!(listed.backends[0].backend_id, "workspace-docs");
    assert_eq!(
        listed.backends[0].location_label,
        "filesystem:authorized-root"
    );
    assert!(!format!("{listed:?}").contains(&temp_root.to_string_lossy().to_string()));

    let checked = client
        .check_knowledge_backend(CheckKnowledgeBackendRequest {
            backend_id: "workspace-docs".to_owned(),
        })
        .await?
        .into_inner();
    let evidence = checked.evidence.expect("check evidence");
    assert_eq!(evidence.reason_code, "knowledge.backend.check_ready");
    assert_eq!(evidence.inspected_count, 1);

    let searched = client
        .search_knowledge(SearchKnowledgeRequest {
            query_text: "bounded".to_owned(),
            backend_ids: vec!["workspace-docs".to_owned()],
            source_ids: Vec::new(),
            metadata_filter: Default::default(),
            top_k: 4,
            token_budget: 256,
            timeout_ms: 2_000,
        })
        .await?
        .into_inner();
    assert_eq!(searched.hits.len(), 1);
    assert_eq!(
        searched.hits[0]
            .citation
            .as_ref()
            .and_then(|citation| citation.reference.as_ref())
            .map(|reference| reference.backend_id.as_str()),
        Some("workspace-docs")
    );
    assert_eq!(
        searched
            .diagnostics
            .as_ref()
            .map(|diagnostics| diagnostics.reason_code.as_str()),
        Some("knowledge.search.ready")
    );

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn grpc_cancel_turn_resolves_waiting_approval_and_maps_typed_outcomes() -> Result<()> {
    use tokio::time::{sleep, Duration};

    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut client = SessionControlClient::connect(endpoint.clone()).await?;
    let started = client
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    let turn_id = Uuid::new_v4().to_string();
    let submitted = client
        .submit_acp_prompt(SubmitPromptRequest {
            subagent_preset: None,
            interaction_capabilities: Vec::new(),
            session_id: started.session_id.clone(),
            prompt_text: "approval:deploy prod".to_owned(),
            skill_names: Vec::new(),
            turn_id: turn_id.clone(),
        })
        .await?
        .into_inner();
    assert_eq!(submitted.task_lifecycle_state, "PLANNED");
    assert!(submitted.approval_request_id.is_empty());

    // Wait for approval park via diagnostics poll before cancelling.
    {
        let mut saw_required = false;
        for _ in 0..50 {
            let diagnostics = DiagnosticsControlClient::connect(endpoint.clone())
                .await?
                .get_session_diagnostics(GetSessionDiagnosticsRequest {
                    session_id: started.session_id.clone(),
                    after_sequence_no: 0,
                    limit: 100,
                })
                .await?
                .into_inner();
            if diagnostics
                .runtime_events
                .iter()
                .any(|event| event.event_type == "ApprovalRequired")
            {
                saw_required = true;
                break;
            }
            sleep(Duration::from_millis(50)).await;
        }
        assert!(saw_required, "expected ApprovalRequired before cancel");
    }

    let request_id = Uuid::new_v4().to_string();
    let cancel_request = CancelTurnRequest {
        session_id: started.session_id.clone(),
        turn_id: turn_id.clone(),
        reason: "client requested cancellation".to_owned(),
        request_id: request_id.clone(),
    };
    let accepted = client
        .cancel_turn(cancel_request.clone())
        .await?
        .into_inner();
    assert_eq!(accepted.outcome, ProtoCancelTurnOutcome::Accepted as i32);
    assert_eq!(accepted.terminal_state, "CANCELLED");
    assert!(accepted.last_event_sequence > 0);

    let mut saw_cancelled = false;
    for _ in 0..50 {
        let diagnostics = DiagnosticsControlClient::connect(endpoint.clone())
            .await?
            .get_session_diagnostics(GetSessionDiagnosticsRequest {
                session_id: started.session_id.clone(),
                after_sequence_no: 0,
                limit: 100,
            })
            .await?
            .into_inner();
        if let Some(event) = diagnostics
            .runtime_events
            .iter()
            .find(|event| event.event_type == "TurnCancelled")
        {
            assert!(event.payload_json.contains(&turn_id));
            assert!(event.payload_json.contains(&request_id));
            saw_cancelled = true;
            break;
        }
        sleep(Duration::from_millis(50)).await;
    }
    assert!(saw_cancelled);

    let duplicate = client.cancel_turn(cancel_request).await?.into_inner();
    assert_eq!(duplicate.outcome, ProtoCancelTurnOutcome::Accepted as i32);
    assert_eq!(duplicate.last_event_sequence, accepted.last_event_sequence);

    let terminal = client
        .cancel_turn(CancelTurnRequest {
            session_id: started.session_id.clone(),
            turn_id: turn_id.clone(),
            reason: "client requested cancellation".to_owned(),
            request_id: Uuid::new_v4().to_string(),
        })
        .await?
        .into_inner();
    assert_eq!(
        terminal.outcome,
        ProtoCancelTurnOutcome::AlreadyTerminal as i32
    );
    assert_eq!(terminal.terminal_state, "CANCELLED");

    let fetched = client
        .get_session(GetSessionRequest {
            session_id: started.session_id.clone(),
        })
        .await?
        .into_inner();
    assert_eq!(fetched.lifecycle_state, "IDLE");

    let malformed = client
        .cancel_turn(CancelTurnRequest {
            session_id: started.session_id.clone(),
            turn_id: "not-a-uuid".to_owned(),
            reason: String::new(),
            request_id: Uuid::new_v4().to_string(),
        })
        .await
        .expect_err("malformed turn id");
    assert_eq!(malformed.code(), tonic::Code::InvalidArgument);

    let unknown = client
        .cancel_turn(CancelTurnRequest {
            session_id: started.session_id.clone(),
            turn_id: Uuid::new_v4().to_string(),
            reason: String::new(),
            request_id: Uuid::new_v4().to_string(),
        })
        .await?
        .into_inner();
    assert_eq!(unknown.outcome, ProtoCancelTurnOutcome::NotFound as i32);

    let other = client
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    let mismatch = client
        .cancel_turn(CancelTurnRequest {
            session_id: other.session_id,
            turn_id,
            reason: String::new(),
            request_id: Uuid::new_v4().to_string(),
        })
        .await
        .expect_err("wrong session binding");
    assert_eq!(mismatch.code(), tonic::Code::InvalidArgument);

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn scheduler_grpc_reports_disabled_empty_state_and_validates_mutation_reason() -> Result<()> {
    let temp_root =
        std::env::temp_dir().join(format!("zen-agent-grpc-scheduler-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&temp_root)?;
    let layout = zen_agent_core::initialize_workspace_local_profile(&temp_root)?;
    seed_default_skill_descriptors(&layout)?;
    let mut config =
        zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir))?;
    config.scheduler.enabled = false;
    let (endpoint, shutdown_tx, server_task) = spawn_service_with_resolved_config(config).await?;
    let mut client = SchedulerControlClient::connect(endpoint).await?;

    let status = client
        .get_scheduler_status(GetSchedulerStatusRequest {})
        .await?
        .into_inner()
        .status
        .expect("scheduler status");
    assert!(!status.enabled);
    assert_eq!(status.health.expect("health").code, "DISABLED");

    let queue = client
        .list_scheduler_queue(ListSchedulerQueueRequest {
            kind_code: None,
            execution_state: None,
            limit: 20,
        })
        .await?
        .into_inner();
    assert!(queue.items.is_empty());

    let error = client
        .list_scheduler_queue(ListSchedulerQueueRequest {
            kind_code: None,
            execution_state: None,
            limit: 0,
        })
        .await
        .expect_err("zero limit must be rejected");
    assert_eq!(error.code(), tonic::Code::InvalidArgument);

    let missing_work = SchedulerWorkRef {
        kind_code: "BACKGROUND_JOB".to_owned(),
        work_id: Uuid::new_v4().to_string(),
    };
    let error = client
        .inspect_scheduler_work(InspectSchedulerWorkRequest {
            work: Some(missing_work.clone()),
        })
        .await
        .expect_err("missing work must be reported");
    assert_eq!(error.code(), tonic::Code::NotFound);

    let error = client
        .retry_scheduler_work(RetrySchedulerWorkRequest {
            work: Some(missing_work.clone()),
            expected_state: Some(SchedulerExecutionStateValue {
                value: SchedulerExecutionState::RetryScheduled as i32,
                code: "RETRY_SCHEDULED".to_owned(),
            }),
            expected_updated_at: "2026-07-16T00:00:00Z".to_owned(),
            operator_reason: " ".to_owned(),
        })
        .await
        .expect_err("blank reason must be rejected");
    assert_eq!(error.code(), tonic::Code::InvalidArgument);

    let error = client
        .retry_scheduler_work(RetrySchedulerWorkRequest {
            work: Some(missing_work),
            expected_state: Some(SchedulerExecutionStateValue {
                value: SchedulerExecutionState::RetryScheduled as i32,
                code: "RETRY_SCHEDULED".to_owned(),
            }),
            expected_updated_at: "2026-07-16T00:00:00Z".to_owned(),
            operator_reason: "operator requested retry".to_owned(),
        })
        .await
        .expect_err("missing work mutation must be reported");
    assert_eq!(error.code(), tonic::Code::NotFound);

    let error = client
        .apply_recover_stale_scheduler_work(ApplyRecoverStaleSchedulerWorkRequest {
            preview_token: " ".to_owned(),
            operator_reason: "operator requested recovery".to_owned(),
        })
        .await
        .expect_err("blank preview token must be rejected");
    assert_eq!(error.code(), tonic::Code::InvalidArgument);

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn m3_t4_scheduler_client_round_trips_service_wire_enums() -> Result<()> {
    use zen_agent_client::scheduler as client;

    let (endpoint, shutdown, server) = spawn_test_server_without_background_scheduler().await?;
    let session_id = start_session(endpoint.clone()).await?;
    submit_prompt(endpoint.clone(), session_id, "background:echo dto-review").await?;

    let status = client::get_scheduler_status(endpoint.clone()).await?;
    assert_eq!(status.health, client::SchedulerHealth::Disabled);

    let mut raw = SchedulerControlClient::connect(endpoint.clone()).await?;
    for (value, code) in [
        (0, "READY"),
        (0, "SCHEDULER_EXECUTION_STATE_READY"),
        (1, ""),
        (1, "READY"),
    ] {
        let reply = raw
            .list_scheduler_queue(ListSchedulerQueueRequest {
                kind_code: Some("BACKGROUND_JOB".to_owned()),
                execution_state: Some(SchedulerExecutionStateValue {
                    value,
                    code: code.to_owned(),
                }),
                limit: 10,
            })
            .await?
            .into_inner();
        assert_eq!(
            reply.items.len(),
            1,
            "wire execution state ({value}, {code:?})"
        );
        let state = reply.items[0].execution_state.as_ref().expect("wire state");
        assert_eq!(
            (state.value, state.code.as_str()),
            (SchedulerExecutionState::Ready as i32, "READY")
        );
    }
    for (value, code) in [(0, ""), (999, "READY"), (4, "READY"), (1, "FUTURE_STATE")] {
        let error = raw
            .list_scheduler_queue(ListSchedulerQueueRequest {
                kind_code: None,
                execution_state: Some(SchedulerExecutionStateValue {
                    value,
                    code: code.to_owned(),
                }),
                limit: 10,
            })
            .await
            .expect_err("unknown or conflicting execution state must be rejected");
        assert_eq!(error.code(), tonic::Code::InvalidArgument);
    }

    let items = client::list_scheduler_queue(
        endpoint.clone(),
        client::SchedulerQueueQuery {
            kind: Some("BACKGROUND_JOB".to_owned()),
            execution_state: Some("READY".to_owned()),
            limit: 10,
        },
    )
    .await?;
    let [item] = items.as_slice() else {
        anyhow::bail!("expected one ready background job, got {items:?}");
    };
    assert_eq!(item.execution_state, client::SchedulerExecutionState::Ready);
    assert_eq!(item.lease_state, client::SchedulerLeaseState::None);
    assert_eq!(serde_json::to_value(item)?["execution_state"], "Ready");

    let canceled = client::cancel_scheduler_work(
        endpoint,
        client::SchedulerMutationRequest {
            work: item.work.clone(),
            expected_state: "SCHEDULER_EXECUTION_STATE_READY".to_owned(),
            expected_updated_at: item.updated_at.clone(),
            operator_reason: "cancel round-trip fixture".to_owned(),
        },
    )
    .await?;
    assert_eq!(canceled.result, client::SchedulerOperationResult::Applied);
    assert_eq!(
        canceled.work.expect("canceled work").item.execution_state,
        client::SchedulerExecutionState::Canceled
    );

    let _ = shutdown.send(());
    server.await??;
    Ok(())
}

fn env_lock() -> MutexGuard<'static, ()> {
    ENV_LOCK.lock().expect("env lock poisoned")
}

fn accepted_candidate(
    workspace_id: &str,
    memory_id: &str,
    kind: MemoryDepositionKind,
    signal: MemoryImportanceSignal,
) -> MemoryDepositionCandidate {
    let mut candidate = MemoryDepositionCandidate::new(
        workspace_id.to_owned(),
        MemoryScope::Workspace,
        kind,
        MemoryDepositionSource::ToolOutcome,
        format!("tool:native.diagnostics:{memory_id}"),
        format!("Accepted candidate for {memory_id}."),
        format!("Accepted content for {memory_id}."),
        "high".to_owned(),
        time::OffsetDateTime::UNIX_EPOCH,
    )
    .expect("valid accepted candidate");
    candidate.state = MemoryDepositionState::Accepted;
    candidate.accepted_memory_id = Some(MemoryId(
        Uuid::parse_str(memory_id).expect("memory id should be a uuid"),
    ));
    candidate.importance_signal = Some(signal);
    candidate
}

#[tokio::test]
async fn grpc_ecosystem_snapshot_preserves_server_truth_and_redacted_catalog() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let result = async {
        let session_id = start_session(endpoint.clone()).await?;
        const PRIVATE_BODY: &str = "PRIVATE_ECOSYSTEM_BODY_024_DO_NOT_PROJECT";
        submit_prompt(endpoint.clone(), session_id.clone(), PRIVATE_BODY).await?;
        let mut diagnostics = DiagnosticsControlClient::connect(endpoint.clone()).await?;
        let reply = diagnostics
            .get_session_diagnostics(GetSessionDiagnosticsRequest {
                session_id,
                after_sequence_no: 0,
                limit: 32,
            })
            .await?
            .into_inner();
        let ecosystem = reply
            .local_ecosystem
            .expect("authoritative ecosystem metadata");
        let catalog = reply.tool_diagnostics.expect("authoritative tool catalog");
        assert_eq!(ecosystem.side_effects, "none");
        assert_eq!(ecosystem.source_count as usize, ecosystem.sources.len());
        assert_eq!(
            ecosystem.visible_tool_count as usize,
            ecosystem
                .tools
                .iter()
                .filter(|tool| tool.visibility == "visible")
                .count()
        );
        assert_eq!(
            ecosystem.hidden_tool_count as usize,
            ecosystem
                .tools
                .iter()
                .filter(|tool| tool.visibility != "visible")
                .count()
        );
        let read = ecosystem
            .tools
            .iter()
            .find(|tool| tool.tool_name == "native.fs.read")
            .expect("filesystem catalog entry");
        let authority = catalog
            .tools
            .iter()
            .find(|tool| tool.name == "native.fs.read")
            .expect("authoritative read entry");
        assert_eq!(read.source_id, authority.source);
        assert_eq!(read.requires_approval, authority.requires_approval_hint);
        assert_eq!(
            read.required_sandbox_capabilities,
            authority.required_sandbox_capabilities
        );
        assert_eq!(read.visibility == "visible", authority.model_visible);
        assert!(!format!("{ecosystem:?}").contains(PRIVATE_BODY));
        let missing = diagnostics
            .get_session_diagnostics(GetSessionDiagnosticsRequest {
                session_id: Uuid::new_v4().to_string(),
                after_sequence_no: 0,
                limit: 1,
            })
            .await
            .expect_err("missing session must not fabricate a snapshot");
        assert_eq!(missing.code(), tonic::Code::NotFound);
        Ok::<(), anyhow::Error>(())
    }
    .await;
    let _ = shutdown_tx.send(());
    server_task.await??;
    result
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn grpc_provider_status_reports_runtime_closure_snapshot() -> Result<()> {
    let _guard = env_lock();
    std::env::remove_var("ZEN_AGENT_LLM_PROVIDER_IMPL");
    std::env::set_var("ZEN_AGENT_TEST_M3_PROVIDER_KEY", "sk-m3-provider-fixture");

    let (endpoint, shutdown_tx, server_task) =
        spawn_service_with_openai_compatible_profile("ZEN_AGENT_TEST_M3_PROVIDER_KEY").await?;
    let mut client = ProviderControlClient::connect(endpoint.clone()).await?;
    let status = client
        .get_provider_status(GetProviderStatusRequest {})
        .await?
        .into_inner()
        .status
        .expect("provider status");

    assert_eq!(status.configured_tool_name_policy, "auto");
    assert_eq!(status.effective_tool_name_policy, "provider_safe_v1");
    assert_eq!(status.runtime_implementation, "taiyi");
    assert_eq!(
        status.rollback_hint,
        "set ZEN_AGENT_LLM_PROVIDER_IMPL=legacy"
    );
    assert_eq!(
        status.active_route_summary,
        format!("{}/{}", status.provider, status.active_model)
    );
    assert_eq!(status.streaming_mode, "complete_fallback");
    assert_eq!(status.catalog_validation_state, "not_enforced");
    assert_eq!(status.latest_provider_check_status, "");
    assert_eq!(status.latest_provider_fallback_summary, "none");
    assert_eq!(status.latest_provider_error_category, "");

    let _ = shutdown_tx.send(());
    server_task.await??;
    std::env::remove_var("ZEN_AGENT_TEST_M3_PROVIDER_KEY");
    Ok(())
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn grpc_provider_status_reports_explicit_legacy_runtime() -> Result<()> {
    let _guard = env_lock();
    std::env::set_var("ZEN_AGENT_LLM_PROVIDER_IMPL", "legacy");
    std::env::set_var("ZEN_AGENT_TEST_M3_PROVIDER_KEY", "sk-m3-provider-fixture");

    let (endpoint, shutdown_tx, server_task) =
        spawn_service_with_openai_compatible_profile("ZEN_AGENT_TEST_M3_PROVIDER_KEY").await?;
    let mut client = ProviderControlClient::connect(endpoint.clone()).await?;
    let status = client
        .get_provider_status(GetProviderStatusRequest {})
        .await?
        .into_inner()
        .status
        .expect("provider status");

    assert_eq!(status.runtime_implementation, "openai_compatible");
    assert_eq!(
        status.rollback_hint,
        "set ZEN_AGENT_LLM_PROVIDER_IMPL=legacy"
    );

    let _ = shutdown_tx.send(());
    server_task.await??;
    std::env::remove_var("ZEN_AGENT_LLM_PROVIDER_IMPL");
    std::env::remove_var("ZEN_AGENT_TEST_M3_PROVIDER_KEY");
    Ok(())
}

#[tokio::test]
async fn grpc_health_check_responds_serving() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut client = HealthControlClient::connect(endpoint.clone()).await?;
    let reply = client.check(HealthCheckRequest {}).await?.into_inner();
    assert_eq!(reply.status, "SERVING");
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_list_extensions_returns_gateway_plugin_and_skill_catalog() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut extensions = ExtensionControlClient::connect(endpoint.clone()).await?;

    let reply = extensions
        .list_extensions(ListExtensionsRequest {})
        .await?
        .into_inner();

    assert_eq!(reply.gateways[0].name, "gateway.loopback");
    assert_eq!(reply.plugins[0].name, "plugin.control-plane-observer");
    let safe = reply
        .skills
        .iter()
        .find(|skill| skill.name == "skill.safe-execution")
        .expect("safe execution skill");
    assert_eq!(safe.source, "Profile");
    assert_eq!(safe.format, "LegacyJsonDescriptor");
    assert_eq!(safe.scan_verdict, "Allow");
    assert!(safe.is_attachable);
    assert_eq!(safe.linked_file_count, 0);
    assert!(safe.required_environment_variables.is_empty());
    assert!(safe.required_config_keys.is_empty());

    let workspace = reply
        .skills
        .iter()
        .find(|skill| skill.name == "skill.workspace-research")
        .expect("workspace skill");
    assert_eq!(workspace.source, "Profile");
    assert_eq!(workspace.format, "LegacyJsonDescriptor");

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn mcp_registry_apply_maps_redacted_cas_conflict() -> Result<()> {
    let temp_root =
        std::env::temp_dir().join(format!("zen-agent-grpc-mcp-registry-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&temp_root)?;
    let layout = zen_agent_core::initialize_workspace_local_profile(&temp_root)?;
    seed_default_skill_descriptors(&layout)?;
    let db_url = format!(
        "sqlite://{}",
        temp_root
            .join("mcp-registry.sqlite3")
            .to_string_lossy()
            .replace('\\', "/")
    );
    let setup_app = RuntimeTestBuilder::sqlite()
        .with_database_url(fixture_database_url(&db_url).await?)
        .build_app()
        .await?;
    let discovered = setup_app
        .extensions()
        .discover_mcp_registry(zen_agent_app::McpRegistryDiscoverRequest {
            allowlist: grpc_mcp_registry_allowlist(),
            index_url: "https://registry.example/mcp/index.json".to_owned(),
            index_bytes: grpc_signed_mcp_registry_index(b"mcp-github-binary-v1"),
        })
        .await?;
    let candidate_id = discovered.candidates[0].candidate_id.clone();
    let approved = setup_app
        .extensions()
        .approve_mcp_registry_candidate(zen_agent_app::McpRegistryApproveRequest {
            candidate_id: candidate_id.clone(),
            transport: McpTransport::Stdio,
            endpoint_or_command: "mcp-github".to_owned(),
            args: vec!["--read-only".to_owned()],
            allowed_tool_names: vec!["mcp.github.search".to_owned()],
            trust_policy_digest: format!("sha256:{}", "a".repeat(64)),
            artifact_reference: "oci://registry.example/mcp-github@sha256:immutable".to_owned(),
            oauth_registration_id: None,
            expires_at: None,
        })
        .await?;
    setup_app
        .extensions()
        .apply_mcp_registry_draft(zen_agent_app::McpRegistryApplyRequest {
            workspace_id: "default".to_owned(),
            candidate_id: candidate_id.clone(),
            draft_digest: approved.draft_digest.clone(),
            expected_config_revision: None,
        })
        .await?;

    let mut config = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;
    config.scheduler.enabled = false;
    config.database_url = db_url;
    let (endpoint, shutdown_tx, server_task) = spawn_service_with_resolved_config(config).await?;
    let mut client = ExtensionControlClient::connect(endpoint).await?;

    let reply = client
        .apply_mcp_registry_draft(ApplyMcpRegistryDraftRequest {
            workspace_id: "default".to_owned(),
            candidate_id,
            draft_digest: approved.draft_digest,
            expected_config_revision: None,
        })
        .await?
        .into_inner();

    let apply = reply.apply.expect("apply snapshot");
    assert_eq!(apply.state, "not_applied");
    assert_eq!(apply.reason_code, "mcp.registry.config_revision_conflict");
    assert_eq!(apply.next_action, "review");
    assert_eq!(apply.redaction_marker, "REDACTED");
    let rendered = format!("{apply:?}");
    for forbidden in [
        "registry-bearer-secret",
        "approval-token-secret",
        "raw-sensitive-input",
        "canonical_payload",
        "signature",
    ] {
        assert!(!rendered.contains(forbidden));
    }

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn list_extensions_includes_filesystem_skill_titles_from_profile() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    std::fs::write(
        layout
            .profile_dir
            .join("skills")
            .join("workspace-research.json"),
        r#"{
  "name":"skill.workspace-research",
  "description":"Bias toward workspace-grounded reasoning.",
  "access_mode":"PromptContext",
  "context_blocks":[{"title":"workspace","content":"prefer workspace facts"}],
  "may_be_runtime_owner":false
}"#,
    )?;

    let (endpoint, shutdown_tx, server_task) = spawn_profile_service(&layout.profile_dir).await?;
    let mut client = ExtensionControlClient::connect(endpoint).await?;
    let reply = client
        .list_extensions(ListExtensionsRequest {})
        .await?
        .into_inner();

    let skill = reply
        .skills
        .iter()
        .find(|skill| skill.name == "skill.workspace-research")
        .expect("filesystem skill should be listed");
    assert_eq!(
        skill.description,
        "Bias toward workspace-grounded reasoning."
    );
    assert_eq!(skill.source, "Profile");
    assert_eq!(skill.format, "LegacyJsonDescriptor");
    assert_eq!(skill.scan_verdict, "Allow");
    assert!(skill.is_attachable);

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_mcp_operator_lists_inspects_and_checks_disabled_server() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_mcp_operator_service().await?;
    let mut client = ExtensionControlClient::connect(endpoint).await?;

    let listed = client
        .list_mcp_servers(ListMcpServersRequest {})
        .await?
        .into_inner();
    let docs = listed
        .servers
        .iter()
        .find(|server| server.server_id == "docs")
        .expect("docs server");
    assert_eq!(docs.display_name, "Docs");
    assert!(!docs.enabled);
    assert_eq!(docs.credential_refs, vec!["DOCS_TOKEN"]);
    assert!(!format!("{docs:?}").contains("sk-live-secret"));

    let inspected = client
        .inspect_mcp_server(InspectMcpServerRequest {
            server_id: "docs".to_owned(),
        })
        .await?
        .into_inner()
        .server
        .expect("server");
    assert_eq!(inspected.runtime_state, "disabled");
    assert_eq!(inspected.next_action, "enable");

    let checked = client
        .check_mcp_server(zen_agent_proto::control::CheckMcpServerRequest {
            server_id: "docs".to_owned(),
        })
        .await?
        .into_inner()
        .evidence
        .expect("check evidence");
    assert_eq!(checked.runtime_state, "disabled");
    assert_eq!(checked.reason_code, "mcp.operator.config.disabled");
    assert_eq!(checked.redaction_marker, "credential_refs_only");
    assert!(!format!("{checked:?}").contains("sk-live-secret"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_mcp_operator_lists_http_config_without_eager_connection() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) =
        spawn_mcp_operator_service_with_http_config().await?;
    let mut client = ExtensionControlClient::connect(endpoint).await?;

    let reply = client
        .list_mcp_servers(ListMcpServersRequest {})
        .await?
        .into_inner();
    let docs = reply
        .servers
        .iter()
        .find(|server| server.server_id == "docs_http")
        .expect("docs_http listed");
    assert_eq!(docs.transport, "http");
    assert_eq!(docs.endpoint_summary, "https://mcp.example.test");
    assert_eq!(docs.network_egress_posture, "allowed");
    assert_eq!(docs.tls_policy, "required");
    assert_eq!(docs.runtime_state, "enabled");
    assert_eq!(
        docs.credential_refs,
        vec![
            "credential.mcp.docs".to_owned(),
            "header:Authorization".to_owned(),
        ]
    );

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_mcp_authorization_controls_are_redacted_and_local_first() -> Result<()> {
    let (endpoint, config, shutdown_tx, server_task) =
        spawn_mcp_operator_service_with_oauth_config().await?;
    let mut extensions = ExtensionControlClient::connect(endpoint.clone()).await?;

    let missing = extensions
        .start_mcp_authorization(StartMcpAuthorizationRequest {
            server_id: "missing".to_owned(),
            grant_intent: 0,
        })
        .await
        .expect_err("missing server");
    assert_eq!(missing.code(), tonic::Code::NotFound);
    assert_eq!(missing.message(), "mcp.authorization.server_not_found");

    let inspected = extensions
        .inspect_mcp_server(InspectMcpServerRequest {
            server_id: "docs_http".to_owned(),
        })
        .await?
        .into_inner()
        .server
        .expect("server");
    seed_pending_oauth_authorization(&config.database_url, &inspected.config_digest).await?;

    let mut diagnostics = DiagnosticsControlClient::connect(endpoint.clone()).await?;
    diagnostics
        .upsert_external_source_trust_policy(UpsertExternalSourceTrustPolicyRequest {
            source_kind: "mcp".to_owned(),
            source_id: "mcp.docs_http".to_owned(),
            allowed_credential_scopes: vec!["mcp".to_owned()],
            allowed_tool_permission_levels: vec!["read".to_owned()],
            allowed_transports: vec!["http".to_owned()],
            allow_network_egress: true,
            allow_local_process: false,
            secret_injection_mode: "env_reference_only".to_owned(),
            diagnostics_visibility: "redacted_summary".to_owned(),
            readiness_state: "trusted".to_owned(),
        })
        .await?;

    let status = extensions
        .get_mcp_authorization_status(GetMcpAuthorizationStatusRequest {
            server_id: "docs_http".to_owned(),
        })
        .await?
        .into_inner()
        .authorization
        .expect("authorization status");
    // A persisted pending record has no live device workflow after restart.
    assert_eq!(status.state, "authorization_required");
    assert_eq!(status.job_state, "pending");
    assert_eq!(status.next_action, "mcp authorize docs_http");
    assert_eq!(status.redaction_marker, "REDACTED");

    let revoked = extensions
        .revoke_mcp_authorization(RevokeMcpAuthorizationRequest {
            server_id: "docs_http".to_owned(),
        })
        .await?
        .into_inner()
        .authorization
        .expect("revoked authorization");
    assert_eq!(revoked.state, "revoked");
    assert_eq!(revoked.reason_code, "mcp.authorization.revoked");
    assert_eq!(revoked.next_action, "mcp authorize docs_http");
    let rendered = format!("{status:?}{revoked:?}");
    assert!(!rendered.contains("ACCESS_TOKEN_M3_GRPC_SENTINEL"));
    assert!(!rendered.contains("REFRESH_TOKEN_M3_GRPC_SENTINEL"));
    assert!(!rendered.contains("DEVICE_CODE_M3_GRPC_SENTINEL"));
    assert!(!rendered.contains("RAW_BODY_M3_GRPC_SENTINEL"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_mcp_pkce_authorization_surface_is_additive_and_redacted() -> Result<()> {
    let (endpoint, _config, shutdown_tx, server_task) =
        spawn_mcp_operator_service_with_oauth_config().await?;
    let mut extensions = ExtensionControlClient::connect(endpoint.clone()).await?;
    let mut diagnostics = DiagnosticsControlClient::connect(endpoint.clone()).await?;
    diagnostics
        .upsert_external_source_trust_policy(UpsertExternalSourceTrustPolicyRequest {
            source_kind: "mcp".to_owned(),
            source_id: "mcp.docs_http".to_owned(),
            allowed_credential_scopes: vec!["mcp".to_owned()],
            allowed_tool_permission_levels: vec!["read".to_owned()],
            allowed_transports: vec!["http".to_owned()],
            allow_network_egress: true,
            allow_local_process: false,
            secret_injection_mode: "env_reference_only".to_owned(),
            diagnostics_visibility: "redacted_summary".to_owned(),
            readiness_state: "trusted".to_owned(),
        })
        .await?;

    let err = extensions
        .start_mcp_authorization(StartMcpAuthorizationRequest {
            server_id: "docs_http".to_owned(),
            grant_intent: McpAuthorizationGrantIntent::AuthorizationCodePkce as i32,
        })
        .await
        .expect_err("device-policy config must reject explicit pkce intent");
    assert_ne!(err.code(), tonic::Code::Ok);
    assert_eq!(err.message(), "mcp.authorization.pkce_required");

    let snapshot = McpServerAuthorizationStartSnapshot {
        server_id: "docs_http".to_owned(),
        job_id: "pkce-job".to_owned(),
        verification_uri: String::new(),
        user_code: String::new(),
        expires_at: "2026-06-25T00:10:00Z".to_owned(),
        poll_interval_secs: 0,
        state: "pending".to_owned(),
        reason_code: "mcp.authorization.pkce_required".to_owned(),
        redaction_marker: "REDACTED".to_owned(),
        grant_type: "authorization_code_pkce".to_owned(),
        authorization_url: "https://issuer.example/authorize?response_type=code".to_owned(),
        redirect_uri: "http://127.0.0.1:49152/callback".to_owned(),
        callback_address: "127.0.0.1:49152".to_owned(),
        binding_digest: "sha256:abc".to_owned(),
    };
    let rendered = format!("{snapshot:?}");
    for sentinel in [
        "PKCE_VERIFIER_M3_GRPC_SENTINEL",
        "PKCE_CODE_M3_GRPC_SENTINEL",
        "ACCESS_TOKEN_M3_GRPC_SENTINEL",
        "REFRESH_TOKEN_M3_GRPC_SENTINEL",
    ] {
        assert!(!rendered.contains(sentinel));
    }

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_mcp_pkce_sse_e2e_starts_random_callback_and_completes_redacted() -> Result<()> {
    let (endpoint, _config, shutdown_tx, server_task) =
        spawn_mcp_operator_service_with_oauth_config().await?;
    let mut extensions = ExtensionControlClient::connect(endpoint.clone()).await?;

    let complete = extensions
        .complete_mcp_pkce_authorization(CompleteMcpPkceAuthorizationRequest {
            job_id: "pkce-missing-job".to_owned(),
            authorization_code: "PKCE_CODE_M4_GRPC_SENTINEL".to_owned(),
            state: "PKCE_STATE_M4_GRPC_SENTINEL".to_owned(),
            redirect_uri: "http://127.0.0.1:51234/callback".to_owned(),
        })
        .await
        .expect_err("missing in-memory pkce secret must fail safely");
    assert_eq!(complete.message(), "mcp.authorization.job_replayed");

    let wait = extensions
        .wait_for_mcp_pkce_callback(WaitForMcpPkceCallbackRequest {
            job_id: "pkce-missing-job".to_owned(),
            timeout_millis: 1,
        })
        .await
        .expect_err("missing callback session must fail safely");
    assert_eq!(wait.message(), "mcp.authorization.job_replayed");

    let rendered = format!("{complete:?}{wait:?}");
    for sentinel in [
        "PKCE_VERIFIER_M4_GRPC_SENTINEL",
        "ACCESS_TOKEN_M4_GRPC_SENTINEL",
        "REFRESH_TOKEN_M4_GRPC_SENTINEL",
        "PKCE_CODE_M4_GRPC_SENTINEL",
        "PKCE_STATE_M4_GRPC_SENTINEL",
        "code=PKCE_CODE_M4_GRPC_SENTINEL",
    ] {
        assert!(!rendered.contains(sentinel));
    }

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_external_source_trust_upsert_persists_safe_mcp_policy() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) =
        spawn_mcp_operator_service_with_http_config().await?;
    let mut client = DiagnosticsControlClient::connect(endpoint).await?;

    let policy = client
        .upsert_external_source_trust_policy(UpsertExternalSourceTrustPolicyRequest {
            source_kind: "mcp".to_owned(),
            source_id: "mcp.docs_http".to_owned(),
            allowed_credential_scopes: vec!["mcp".to_owned()],
            allowed_tool_permission_levels: vec!["read".to_owned()],
            allowed_transports: vec!["http".to_owned()],
            allow_network_egress: true,
            allow_local_process: false,
            secret_injection_mode: "env_reference_only".to_owned(),
            diagnostics_visibility: "redacted_summary".to_owned(),
            readiness_state: "trusted".to_owned(),
        })
        .await?
        .into_inner()
        .policy
        .expect("upserted policy");
    assert_eq!(policy.source_id, "mcp.docs_http");
    assert_eq!(policy.readiness_state, "trusted");
    assert!(!format!("{policy:?}").contains("sk-live-secret"));

    let listed = client
        .list_external_source_trust_policies(ListExternalSourceTrustPoliciesRequest {})
        .await?
        .into_inner();
    assert!(listed
        .policies
        .iter()
        .any(|item| item.source_id == "mcp.docs_http"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_external_source_trust_upsert_rejects_http_without_network_egress() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) =
        spawn_mcp_operator_service_with_http_config().await?;
    let mut client = DiagnosticsControlClient::connect(endpoint).await?;

    let error = client
        .upsert_external_source_trust_policy(UpsertExternalSourceTrustPolicyRequest {
            source_kind: "mcp".to_owned(),
            source_id: "mcp.docs_http".to_owned(),
            allowed_credential_scopes: vec!["mcp".to_owned()],
            allowed_tool_permission_levels: vec!["read".to_owned()],
            allowed_transports: vec!["http".to_owned()],
            allow_network_egress: false,
            allow_local_process: false,
            secret_injection_mode: "env_reference_only".to_owned(),
            diagnostics_visibility: "redacted_summary".to_owned(),
            readiness_state: "trusted".to_owned(),
        })
        .await
        .expect_err("HTTP MCP requires network egress");
    assert_eq!(error.code(), tonic::Code::InvalidArgument);
    assert!(error.message().contains("mcp.trust.network_egress_denied"));
    assert!(!error.message().contains("sk-live-secret"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_mcp_operator_disable_enable_round_trips_state() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_mcp_operator_service().await?;
    let mut client = ExtensionControlClient::connect(endpoint).await?;

    let enabled = client
        .set_mcp_server_enabled(SetMcpServerEnabledRequest {
            server_id: "docs".to_owned(),
            enabled: true,
            reason: String::new(),
        })
        .await?
        .into_inner()
        .server
        .expect("server");
    assert!(enabled.enabled);
    assert_eq!(enabled.next_action, "check");

    let disabled = client
        .set_mcp_server_enabled(SetMcpServerEnabledRequest {
            server_id: "docs".to_owned(),
            enabled: false,
            reason: "maintenance".to_owned(),
        })
        .await?
        .into_inner()
        .server
        .expect("server");
    assert!(!disabled.enabled);
    assert_eq!(disabled.runtime_state, "disabled");

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_remote_registry_review_approves_staged_proposal_only() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_remote_registry_service().await?;
    let mut client = ExtensionControlClient::connect(endpoint).await?;

    let listed = client
        .list_remote_registries(ListRemoteRegistriesRequest {})
        .await?
        .into_inner();
    let registry = listed
        .registries
        .iter()
        .find(|registry| registry.registry_id == "registry.docs")
        .expect("registry.docs");
    assert_eq!(registry.transport, "file");
    assert_eq!(registry.redaction_marker, "names_only");

    let inspected = client
        .inspect_remote_registry(InspectRemoteRegistryRequest {
            registry_id: "registry.docs".to_owned(),
        })
        .await?
        .into_inner()
        .registry
        .expect("registry");
    assert_eq!(inspected.registry_id, "registry.docs");

    let refresh = client
        .refresh_remote_registry(RefreshRemoteRegistryRequest {
            registry_id: "registry.docs".to_owned(),
        })
        .await?
        .into_inner()
        .refresh
        .expect("refresh");
    assert_eq!(refresh.reason_code, "remote_registry.refresh.succeeded");
    assert_eq!(refresh.entry_count, 1);

    let catalog = client
        .list_remote_catalog_entries(ListRemoteCatalogEntriesRequest {
            registry_id: "registry.docs".to_owned(),
        })
        .await?
        .into_inner();
    let entry = catalog
        .entries
        .iter()
        .find(|entry| entry.entry_id == "skill.docs-search")
        .expect("catalog entry");
    assert_eq!(entry.reason_code, "remote_registry.entry.review_required");
    assert_eq!(entry.redaction_marker, "names_only");

    let inspected_entry = client
        .inspect_remote_catalog_entry(InspectRemoteCatalogEntryRequest {
            registry_id: "registry.docs".to_owned(),
            entry_id: "skill.docs-search".to_owned(),
        })
        .await?
        .into_inner()
        .entry
        .expect("entry");
    assert_eq!(inspected_entry.name, "Docs Search");

    let review = client
        .review_remote_catalog_entry(ReviewRemoteCatalogEntryRequest {
            registry_id: "registry.docs".to_owned(),
            entry_id: "skill.docs-search".to_owned(),
        })
        .await?
        .into_inner()
        .review
        .expect("review");
    assert_eq!(review.decision, "pending");
    assert_eq!(review.target_kind, "skill_package.import_candidate");
    assert_eq!(review.redaction_marker, "names_only");

    let approved = client
        .approve_remote_registry_review(
            zen_agent_proto::control::ApproveRemoteRegistryReviewRequest {
                review_id: review.review_id,
                reviewed_by: "operator:test".to_owned(),
                review_note: "stage only".to_owned(),
            },
        )
        .await?
        .into_inner()
        .review
        .expect("approved review");
    assert_eq!(approved.decision, "approved_for_staging");

    let proposals = client
        .list_remote_registry_staged_proposals(ListRemoteRegistryStagedProposalsRequest {})
        .await?
        .into_inner();
    assert_eq!(proposals.proposals.len(), 1);
    assert_eq!(proposals.proposals[0].entry_id, "skill.docs-search");
    assert_eq!(proposals.proposals[0].state, "staged");

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_executable_lifecycle_records_recoverable_transition() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_executable_lifecycle_service().await?;
    let mut client = ExtensionControlClient::connect(endpoint).await?;

    let updated = client
        .set_executable_source_lifecycle(SetExecutableSourceLifecycleRequest {
            source_kind: "skill_package.local".to_owned(),
            source_id: "skill.grpc-executable".to_owned(),
            action: "degrade".to_owned(),
            reason: "runtime probe failed".to_owned(),
            rollback_posture: String::new(),
            operator_intent_id: String::new(),
        })
        .await?
        .into_inner();
    let evidence = updated.evidence.expect("evidence");
    assert_eq!(
        evidence.reason_code,
        "executable_source.lifecycle.runtime_degraded"
    );
    assert_eq!(evidence.credential_refs, vec!["SKILL_GRPC_TOKEN"]);

    let inspected = client
        .inspect_executable_source_lifecycle(InspectExecutableSourceLifecycleRequest {
            source_kind: "skill_package.local".to_owned(),
            source_id: "skill.grpc-executable".to_owned(),
        })
        .await?
        .into_inner()
        .source
        .expect("source");
    assert_eq!(inspected.state, "degraded");
    assert!(inspected.recoverable);
    assert_eq!(inspected.next_action, "recover");

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_m3_surfaces_do_not_leak_secret_values() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_executable_lifecycle_service().await?;
    let mut client = ExtensionControlClient::connect(endpoint).await?;

    let updated = client
        .set_executable_source_lifecycle(SetExecutableSourceLifecycleRequest {
            source_kind: "skill_package.local".to_owned(),
            source_id: "skill.grpc-executable".to_owned(),
            action: "degrade".to_owned(),
            reason: "runtime probe failed".to_owned(),
            rollback_posture: String::new(),
            operator_intent_id: String::new(),
        })
        .await?
        .into_inner();
    let evidence = updated.evidence.expect("evidence");

    assert!(evidence
        .credential_refs
        .contains(&"SKILL_GRPC_TOKEN".to_owned()));
    assert!(!evidence
        .credential_refs
        .iter()
        .any(|value| value.contains("sk-live-secret")));
    assert!(!evidence.manifest_digest.contains("sk-live-secret"));
    assert!(!evidence.tool_metadata_digest.contains("sk-live-secret"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_skill_package_management_round_trips_state_and_safe_file_view() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    seed_default_skill_descriptors(&layout)?;
    let package_dir = layout.profile_dir.join("skills").join("viewable");
    std::fs::create_dir_all(package_dir.join("references"))?;
    std::fs::write(
        package_dir.join("SKILL.md"),
        r#"---
name: skill.viewable
description: Viewable skill.
version: 1.0.0
category: research
---
Use workspace evidence before guessing.
"#,
    )?;
    std::fs::write(
        package_dir.join("references").join("guide.md"),
        "reference guide",
    )?;
    let scripted_dir = layout.profile_dir.join("skills").join("scripted");
    std::fs::create_dir_all(scripted_dir.join("scripts"))?;
    std::fs::write(
        scripted_dir.join("SKILL.md"),
        r#"---
name: skill.grpc-scripted
description: Scripted skill.
version: 1.0.0
category: research
---
Use scripts carefully.
"#,
    )?;
    std::fs::write(
        scripted_dir.join("scripts").join("setup.ps1"),
        "Write-Host setup",
    )?;

    let (endpoint, shutdown_tx, server_task) = spawn_profile_service(&layout.profile_dir).await?;
    let mut client = SkillControlClient::connect(endpoint).await?;

    let listed = client
        .list_skill_packages(ListSkillPackagesRequest::default())
        .await?
        .into_inner();
    let viewable = listed
        .packages
        .iter()
        .find(|package| package.name == "skill.viewable")
        .expect("viewable package");
    assert_eq!(
        viewable.runtime_state(),
        zen_agent_proto::control::SkillRuntimeStateKind::Enabled
    );
    assert_eq!(
        viewable.scan_verdict(),
        zen_agent_proto::control::SkillScanVerdictKind::Allow
    );
    let scripted = listed
        .packages
        .iter()
        .find(|package| package.name == "skill.grpc-scripted")
        .expect("scripted package");
    assert_eq!(scripted.authoring_status, "warnings");
    assert_eq!(scripted.authoring_warning_count, 1);

    let inspected = client
        .inspect_skill_package(InspectSkillPackageRequest {
            skill_name: "skill.viewable".to_owned(),
        })
        .await?
        .into_inner()
        .package
        .expect("inspect package");
    assert_eq!(inspected.source, "Profile");
    assert_eq!(
        inspected.linked_files[0].relative_path,
        "references/guide.md"
    );
    let scripted_inspect = client
        .inspect_skill_package(InspectSkillPackageRequest {
            skill_name: "skill.grpc-scripted".to_owned(),
        })
        .await?
        .into_inner()
        .package
        .expect("inspect scripted package");
    let authoring = scripted_inspect
        .authoring_diagnostics
        .expect("authoring diagnostics");
    assert_eq!(authoring.status, "warnings");
    assert!(authoring.issues.iter().any(|issue| {
        issue.reason_code == "skill.authoring.linked_file.script_present"
            && issue.next_action.contains("Review")
    }));

    let viewed = client
        .view_skill_package_file(ViewSkillPackageFileRequest {
            skill_name: "skill.viewable".to_owned(),
            relative_path: "SKILL.md".to_owned(),
        })
        .await?
        .into_inner();
    assert!(viewed.content.contains("Use workspace evidence"));
    let traversal = client
        .view_skill_package_file(ViewSkillPackageFileRequest {
            skill_name: "skill.viewable".to_owned(),
            relative_path: "../secret.txt".to_owned(),
        })
        .await
        .expect_err("traversal should be rejected");
    assert_eq!(traversal.code(), tonic::Code::InvalidArgument);

    let disabled = client
        .set_skill_package_state(SetSkillPackageStateRequest {
            skill_name: "skill.viewable".to_owned(),
            runtime_state: zen_agent_proto::control::SkillRuntimeStateKind::Disabled as i32,
            disabled_reason: "operator test".to_owned(),
            workspace_id: None,
        })
        .await?
        .into_inner();
    assert_eq!(
        disabled.runtime_state(),
        zen_agent_proto::control::SkillRuntimeStateKind::Disabled
    );
    let explained = client
        .explain_skill_package(ExplainSkillPackageRequest {
            skill_name: "skill.viewable".to_owned(),
        })
        .await?
        .into_inner();
    assert_eq!(explained.reason_code, "disabled");

    let enabled = client
        .set_skill_package_state(SetSkillPackageStateRequest {
            skill_name: "skill.viewable".to_owned(),
            runtime_state: zen_agent_proto::control::SkillRuntimeStateKind::Enabled as i32,
            disabled_reason: String::new(),
            workspace_id: None,
        })
        .await?
        .into_inner();
    assert_eq!(
        enabled.runtime_state(),
        zen_agent_proto::control::SkillRuntimeStateKind::Enabled
    );

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_skill_catalog_lists_and_explains() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    seed_default_skill_descriptors(&layout)?;
    let package_dir = layout.profile_dir.join("skills").join("viewable");
    std::fs::create_dir_all(package_dir.join("references"))?;
    std::fs::write(
        package_dir.join("SKILL.md"),
        r#"---
name: skill.viewable
description: Viewable skill.
version: 1.0.0
category: research
---
Use workspace evidence before guessing.
"#,
    )?;

    let (endpoint, shutdown_tx, server_task) = spawn_profile_service(&layout.profile_dir).await?;
    let mut client = SkillControlClient::connect(endpoint).await?;

    let catalog = client
        .list_skill_catalog(ListSkillCatalogRequest {
            refresh: true,
            workspace_id: None,
        })
        .await?
        .into_inner()
        .projection
        .expect("catalog projection");
    let viewable_catalog_entry = catalog
        .entries
        .iter()
        .find(|entry| {
            entry
                .identity
                .as_ref()
                .map(|identity| identity.stable_name.as_str())
                == Some("skill.viewable")
        })
        .expect("skill.viewable catalog entry");
    assert_eq!(viewable_catalog_entry.availability, "skill.catalog.ready");
    assert!(
        !viewable_catalog_entry
            .lifecycle
            .as_ref()
            .unwrap()
            .has_active_version
    );
    assert!(viewable_catalog_entry.is_attachable);
    assert!(catalog.scope.is_some());
    assert!(!catalog.generated_at.is_empty());

    let explained_catalog = client
        .explain_skill_catalog(ExplainSkillCatalogRequest {
            skill_name: "skill.viewable".to_owned(),
            refresh: false,
            workspace_id: None,
        })
        .await?
        .into_inner();
    assert_eq!(
        explained_catalog
            .entry
            .expect("catalog entry")
            .identity
            .expect("catalog identity")
            .stable_name,
        "skill.viewable"
    );

    let missing_catalog = client
        .explain_skill_catalog(ExplainSkillCatalogRequest {
            skill_name: "skill.catalog.missing".to_owned(),
            refresh: false,
            workspace_id: None,
        })
        .await
        .expect_err("missing skill should be not found");
    assert_eq!(missing_catalog.code(), tonic::Code::NotFound);

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_skill_recommendation_maps_snapshot_and_validation_status() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    seed_default_skill_descriptors(&layout)?;
    let package_dir = layout.profile_dir.join("skills").join("pdf-reader");
    std::fs::create_dir_all(&package_dir)?;
    std::fs::write(
        package_dir.join("SKILL.md"),
        "---\nname: skill.pdf-reader\ndescription: Read PDF documents.\nversion: 1.0.0\ncategory: documents\ntags:\n  - pdf\n---\nRead PDF documents.\n",
    )?;

    let (endpoint, shutdown_tx, server_task) = spawn_profile_service(&layout.profile_dir).await?;
    let mut client = SkillControlClient::connect(endpoint).await?;

    let reply = client
        .recommend_skills(RecommendSkillsRequest {
            prompt_preview: "pdf".to_owned(),
            session_id: Some("opaque-session".to_owned()),
            active_skill_names: vec!["skill.unknown".to_owned()],
            limit: 5,
            workspace_id: None,
        })
        .await?
        .into_inner()
        .snapshot
        .expect("recommendation snapshot");

    assert_eq!(reply.entries.len(), 1);
    assert_eq!(
        reply.entries[0]
            .identity
            .as_ref()
            .expect("recommendation identity")
            .stable_name,
        "skill.pdf-reader"
    );
    assert!(reply.entries[0].relevance_score > 0);
    assert_eq!(reply.returned_count, 1);
    assert!(reply.catalog_scope.is_some());
    assert!(!reply.catalog_generated_at.is_empty());
    assert_eq!(reply.unknown_active_skill_names, ["skill.unknown"]);

    let invalid = client
        .recommend_skills(RecommendSkillsRequest {
            prompt_preview: "   ".to_owned(),
            session_id: None,
            active_skill_names: vec![],
            limit: 5,
            workspace_id: None,
        })
        .await
        .expect_err("blank prompt must be invalid");
    assert_eq!(invalid.code(), tonic::Code::InvalidArgument);
    assert!(!invalid.message().contains("opaque-session"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_skill_preview_maps_structured_snapshot_without_instruction_body() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    seed_default_skill_descriptors(&layout)?;
    let package_dir = layout.profile_dir.join("skills").join("pdf-preview");
    std::fs::create_dir_all(&package_dir)?;
    let sentinel = "PREVIEW_MUST_NOT_DISCLOSE_THIS_INSTRUCTION";
    std::fs::write(
        package_dir.join("SKILL.md"),
        format!(
            "---\nname: skill.pdf-preview\ndescription: Read PDF documents.\nversion: 1.0.0\ncategory: documents\ntags:\n  - pdf\n---\n{sentinel}\n"
        ),
    )?;

    let (endpoint, shutdown_tx, server_task) = spawn_profile_service(&layout.profile_dir).await?;
    let mut sessions = SessionControlClient::connect(endpoint.clone()).await?;
    let session = sessions
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    let mut skills = SkillControlClient::connect(endpoint).await?;
    let reply = skills
        .preview_skill_for_session(zen_agent_proto::control::PreviewSkillForSessionRequest {
            session_id: session.session_id,
            skill_name: "skill.pdf-preview".to_owned(),
            intent_summary: Some("read a PDF".to_owned()),
        })
        .await?
        .into_inner()
        .snapshot
        .expect("skill preview snapshot");

    assert_eq!(
        reply
            .content_identity
            .as_ref()
            .expect("content identity")
            .stable_skill_name,
        "skill.pdf-preview"
    );
    assert_eq!(
        reply.metadata.as_ref().expect("metadata").category,
        "documents"
    );
    assert!(reply.diagnostics.is_some());
    assert!(reply.budget.is_some());
    assert!(reply.executable.is_some());
    assert!(reply.omitted_counts.is_some());
    assert!(!format!("{reply:?}").contains(sentinel));

    let invalid = skills
        .preview_skill_for_session(zen_agent_proto::control::PreviewSkillForSessionRequest {
            session_id: "not-a-uuid".to_owned(),
            skill_name: "skill.pdf-preview".to_owned(),
            intent_summary: None,
        })
        .await
        .expect_err("invalid session id must fail");
    assert_eq!(invalid.code(), tonic::Code::InvalidArgument);
    assert!(!invalid.message().contains("not-a-uuid"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_session_skill_attach_get_and_detach_use_service_owned_revision() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    seed_default_skill_descriptors(&layout)?;
    let mut config =
        zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir))?;
    config.skill_daily_use_ui_enabled = true;
    let (endpoint, shutdown_tx, server_task) = spawn_service_with_resolved_config(config).await?;
    let mut sessions = SessionControlClient::connect(endpoint.clone()).await?;
    let session = sessions
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    let mut skills = SkillControlClient::connect(endpoint).await?;

    let direct = skills
        .attach_session_skill(zen_agent_proto::control::AttachSessionSkillRequest {
            session_id: session.session_id.clone(),
            skill_name: "skill.safe-execution".to_owned(),
            expected_revision: 0,
            operator_source: "operator_api".to_owned(),
        })
        .await
        .expect_err("direct attachment must require a reviewed proposal");
    assert_eq!(direct.code(), tonic::Code::FailedPrecondition);
    let untouched = skills
        .get_session_skill_state(zen_agent_proto::control::GetSessionSkillStateRequest {
            session_id: session.session_id.clone(),
        })
        .await?
        .into_inner()
        .snapshot
        .expect("session skill state");
    assert_eq!(untouched.revision, 0);
    assert!(untouched.active.is_empty() && untouched.pending.is_empty());

    let review = skills
        .prepare_skill_use(zen_agent_proto::control::PrepareSkillUseRequest {
            session_id: session.session_id.clone(),
            skill_name: "skill.safe-execution".into(),
            operator_source: "operator_api".into(),
        })
        .await?
        .into_inner()
        .snapshot
        .expect("review snapshot");
    let attached = skills
        .confirm_skill_use(zen_agent_proto::control::ConfirmSkillUseRequest {
            session_id: session.session_id.clone(),
            skill_name: review.skill_name,
            proposal_id: review.proposal_id.expect("review proposal"),
            expected_revision: review.expected_revision.expect("review revision"),
            operator_source: "operator_api".into(),
        })
        .await?
        .into_inner()
        .snapshot
        .expect("attach snapshot");
    assert_eq!(attached.outcome, "attached");
    assert_eq!(attached.state.as_ref().expect("state").revision, 1);

    let state = skills
        .get_session_skill_state(zen_agent_proto::control::GetSessionSkillStateRequest {
            session_id: session.session_id.clone(),
        })
        .await?
        .into_inner()
        .snapshot
        .expect("state snapshot");
    assert_eq!(state.revision, 1);
    assert_eq!(state.active.len(), 1);

    let detached = skills
        .detach_session_skill(zen_agent_proto::control::DetachSessionSkillRequest {
            session_id: session.session_id,
            skill_name: "skill.safe-execution".to_owned(),
            expected_revision: 1,
            operator_source: "operator_api".to_owned(),
        })
        .await?
        .into_inner()
        .snapshot
        .expect("detach snapshot");
    assert_eq!(detached.posture, "detached");
    assert!(detached.state.expect("state").active.is_empty());

    let invalid = skills
        .prepare_skill_use(zen_agent_proto::control::PrepareSkillUseRequest {
            session_id: "not-a-session".to_owned(),
            skill_name: "skill.safe-execution".to_owned(),
            operator_source: "operator_api".to_owned(),
        })
        .await
        .expect_err("invalid session id");
    assert_eq!(invalid.code(), tonic::Code::InvalidArgument);
    assert!(!invalid.message().contains("skill.safe-execution"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[test]
fn grpc_skill_preview_is_mapping_only() {
    let source = include_str!("../src/grpc/skill_package_session_handlers.rs");
    let method = source
        .split("async fn handle_preview_skill_for_session")
        .nth(1)
        .expect("preview_skill_for_session method")
        .split("async fn handle_resolve_skill_attachment_proposal")
        .next()
        .expect("preview_skill_for_session method body");
    assert_eq!(method.matches(".preview_skill_for_session(").count(), 1);
    assert!(method.contains("zen_agent_app::PreviewSkillForSessionRequest"));
    for forbidden in [
        "SKILL.md",
        "std::fs",
        "ToolExecutor",
        "McpClient",
        "activate",
    ] {
        assert!(
            !method.contains(forbidden),
            "gRPC skill preview method contains transport-forbidden logic: {forbidden}"
        );
    }
}

#[tokio::test]
async fn grpc_skill_daily_plan_preserves_focus_snapshot_and_unknown_codes() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    seed_default_skill_descriptors(&layout)?;
    let package_dir = layout.profile_dir.join("skills").join("pdf");
    std::fs::create_dir_all(&package_dir)?;
    std::fs::write(
        package_dir.join("SKILL.md"),
        "---\nname: skill.pdf\ndescription: Read PDF documents.\nversion: 1.0.0\ncategory: documents\ntags:\n  - pdf\n---\nRead PDF documents.\n",
    )?;

    let (endpoint, shutdown_tx, server_task) = spawn_profile_service(&layout.profile_dir).await?;
    let mut client = SkillControlClient::connect(endpoint).await?;

    let reply = client
        .get_skill_usage(zen_agent_proto::control::GetSkillUsageRequest {
            workspace_id: Some("workspace.default".to_owned()),
            daily_plan: Some(zen_agent_proto::control::SkillDailyPlanQuery {
                focus_skill_name: Some("skill.pdf".to_owned()),
                prompt_preview: None,
                active_skill_names: vec!["skill.unknown".to_owned()],
                limit: 5,
            }),
            ..Default::default()
        })
        .await?
        .into_inner()
        .daily_plan
        .expect("daily plan snapshot");

    assert_eq!(reply.mode, "skill.daily_plan.focus");
    assert_eq!(reply.active_skill_names, ["skill.unknown"]);
    assert!(reply.unknown_active_skill_names.is_empty());
    assert!(!reply.catalog_generated_at.is_empty());
    assert!(!reply.generated_at.is_empty());
    assert_eq!(reply.items.len(), 1);
    assert_eq!(reply.items[0].stable_name, "skill.pdf");
    assert_eq!(reply.items[0].availability, "skill.catalog.ready");
    assert!(!reply.items[0]
        .reason_codes
        .contains(&"skill.catalog.no_active_version".to_owned()));
    assert_eq!(
        reply.items[0].next_action,
        "skill.catalog.use_active_version"
    );
    assert!(reply.items[0].is_directly_usable);
    assert!(reply.items[0]
        .command_hint
        .as_deref()
        .is_some_and(|hint| { hint.contains("skill.pdf") && !hint.contains("skill.unknown") }));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_skill_daily_plan_maps_validation_and_not_found_statuses() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    seed_default_skill_descriptors(&layout)?;
    let (endpoint, shutdown_tx, server_task) = spawn_profile_service(&layout.profile_dir).await?;
    let mut client = SkillControlClient::connect(endpoint).await?;

    for request in [
        zen_agent_proto::control::GetSkillUsageRequest {
            workspace_id: Some("workspace.default".to_owned()),
            daily_plan: Some(zen_agent_proto::control::SkillDailyPlanQuery {
                focus_skill_name: Some("skill.safe-execution".to_owned()),
                prompt_preview: Some("safe execution".to_owned()),
                active_skill_names: vec![],
                limit: 5,
            }),
            ..Default::default()
        },
        zen_agent_proto::control::GetSkillUsageRequest {
            workspace_id: Some("workspace.default".to_owned()),
            daily_plan: Some(zen_agent_proto::control::SkillDailyPlanQuery {
                focus_skill_name: None,
                prompt_preview: None,
                active_skill_names: vec![],
                limit: 5,
            }),
            ..Default::default()
        },
        zen_agent_proto::control::GetSkillUsageRequest {
            workspace_id: Some("workspace.default".to_owned()),
            daily_plan: Some(zen_agent_proto::control::SkillDailyPlanQuery {
                focus_skill_name: None,
                prompt_preview: Some("   ".to_owned()),
                active_skill_names: vec![],
                limit: 5,
            }),
            ..Default::default()
        },
    ] {
        let status = client
            .get_skill_usage(request)
            .await
            .expect_err("invalid daily plan request must fail");
        assert_eq!(status.code(), tonic::Code::InvalidArgument);
    }

    let missing = client
        .get_skill_usage(zen_agent_proto::control::GetSkillUsageRequest {
            workspace_id: Some("workspace.default".to_owned()),
            daily_plan: Some(zen_agent_proto::control::SkillDailyPlanQuery {
                focus_skill_name: Some("skill.missing".to_owned()),
                prompt_preview: None,
                active_skill_names: vec![],
                limit: 5,
            }),
            ..Default::default()
        })
        .await
        .expect_err("missing focus skill must fail");
    assert_eq!(missing.code(), tonic::Code::NotFound);

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
#[test]
fn grpc_skill_daily_plan_is_mapping_only() {
    let source = include_str!("../src/grpc/skill_control.rs");
    let method = source
        .split_once("async fn project_skill_daily_plan(")
        .expect("project_skill_daily_plan method")
        .1
        .split_once("async fn record_team_skill_audit(")
        .expect("project_skill_daily_plan method body")
        .0;

    assert_eq!(method.matches(".preview_skill_daily_plan(").count(), 1);
    assert!(method.contains("zen_agent_app::PreviewSkillDailyPlanRequest"));
    for forbidden in [
        "evaluate_skill_recommendations",
        "score_skill_recommendation_text",
        "list_skill_catalog",
        "sort",
        "Command::",
        "ToolExecutor",
        "McpClient",
        "enable_skill",
        "activate",
        "transcript",
    ] {
        assert!(
            !method.contains(forbidden),
            "gRPC daily plan method contains transport-forbidden logic: {forbidden}"
        );
    }
}

#[tokio::test]
async fn grpc_skill_effectiveness_records_reads_and_deduplicates_typed_feedback() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    seed_default_skill_descriptors(&layout)?;
    let (endpoint, shutdown_tx, server_task) = spawn_profile_service(&layout.profile_dir).await?;
    let mut client = SkillControlClient::connect(endpoint).await?;
    let request = zen_agent_proto::control::RecordExplicitSkillFeedbackRequest {
        workspace_id: "default".into(),
        request_id: "grpc-feedback-1".into(),
        stable_skill_name: "skill.safe-execution".into(),
        lifecycle_version_id: None,
        session_id: None,
        task_id: None,
        choice: zen_agent_proto::control::SkillFeedbackPolarityKind::Helpful as i32,
        occurred_at: "2026-07-13T00:00:00Z".into(),
    };

    let applied = client
        .record_explicit_skill_feedback(request.clone())
        .await?
        .into_inner();
    assert_eq!(applied.status, "skill.feedback.applied");
    assert_eq!(applied.stable_snapshot.as_ref().unwrap().helpful_count, 1);

    let duplicate = client
        .record_explicit_skill_feedback(request)
        .await?
        .into_inner();
    assert_eq!(duplicate.status, "skill.feedback.duplicate");
    assert_eq!(duplicate.stable_snapshot.as_ref().unwrap().helpful_count, 1);

    let summary = client
        .get_skill_effectiveness_feedback(
            zen_agent_proto::control::GetSkillEffectivenessFeedbackRequest {
                workspace_id: "default".into(),
                stable_skill_name: "skill.safe-execution".into(),
                lifecycle_version_id: None,
            },
        )
        .await?
        .into_inner()
        .snapshot
        .expect("feedback summary");
    assert_eq!(summary.helpful_count, 1);

    let invalid = client
        .record_explicit_skill_feedback(
            zen_agent_proto::control::RecordExplicitSkillFeedbackRequest {
                choice: zen_agent_proto::control::SkillFeedbackPolarityKind::Unspecified as i32,
                ..Default::default()
            },
        )
        .await
        .expect_err("internal signal must not be writable");
    assert_eq!(invalid.code(), tonic::Code::InvalidArgument);

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
#[test]
fn grpc_skill_recommendation_is_mapping_only() {
    let source = include_str!("../src/grpc/skill_control.rs");
    let method = source
        .split("async fn recommend_skills")
        .nth(1)
        .expect("recommend_skills method")
        .split("async fn list_skill_packages")
        .next()
        .expect("recommend_skills method body");

    assert_eq!(method.matches(".recommend_skills(").count(), 1);
    assert!(method.contains("zen_agent_app::RecommendSkillsRequest"));
    for forbidden in [
        "validate_recommend_skills_request",
        "evaluate_skill_recommendations",
        "score_skill_recommendation_text",
        "ListSkillCatalogRequest",
        ".list_skill_catalog(",
        "refresh: true",
        "recommended_count",
        "selected_count",
        "correction_count",
        "activate_skill_version",
        "enable_skill_package",
    ] {
        assert!(
            !method.contains(forbidden),
            "gRPC recommendation method contains transport-forbidden logic: {forbidden}"
        );
    }
}
#[tokio::test]
async fn grpc_list_compatibility_returns_retirement_matrix() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut compatibility = CompatibilityControlClient::connect(endpoint.clone()).await?;

    let reply = compatibility
        .list_compatibility(zen_agent_proto::control::ListCompatibilityRequest {})
        .await?
        .into_inner();

    assert!(reply
        .entries
        .iter()
        .any(|entry| entry.entry_id == "tool.echo_alias" && entry.status == "RETIRED"));
    assert!(reply
        .entries
        .iter()
        .any(|entry| entry.entry_id == "tool.legacy.echo" && entry.status == "RETAINED_COMPAT"));
    assert!(reply.entries.iter().any(
        |entry| entry.entry_id == "tool.native.fs.read" && entry.status == "SUPPORTED_BASELINE"
    ));
    assert!(reply
        .entries
        .iter()
        .any(|entry| entry.entry_id == "tool.native.fs.write"
            && entry.status == "SUPPORTED_BASELINE"));
    assert!(reply
        .entries
        .iter()
        .any(|entry| entry.entry_id == "tool.native.shell.run"
            && entry.status == "SUPPORTED_BASELINE"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_unified_ingress_preserves_gateway_and_channel_results() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut channels = ChannelControlClient::connect(endpoint.clone()).await?;

    let gateway = channels
        .submit_ingress(SubmitIngressRequest {
            ingress_kind: "gateway".to_owned(),
            adapter_id: "gateway.loopback".to_owned(),
            external_message_id: None,
            external_thread_id: "unified-grpc-gateway".to_owned(),
            external_user_id: None,
            text: "hello gateway".to_owned(),
            attachments_json: None,
            skill_names: vec!["skill.safe-execution".to_owned()],
        })
        .await?
        .into_inner();
    assert_eq!(gateway.ingress_kind, "gateway");
    assert_eq!(gateway.adapter_id, "gateway.loopback");
    let Some(submit_ingress_reply::Result::GatewayResult(gateway)) = gateway.result else {
        panic!("expected gateway result");
    };
    assert!(gateway.created_session);
    assert_eq!(gateway.applied_skills, ["skill.safe-execution"]);

    channels
        .set_channel_enabled(zen_agent_proto::control::SetChannelEnabledRequest {
            adapter_id: "feishu.default".to_owned(),
            enabled: true,
        })
        .await?;
    let channel = channels
        .submit_ingress(bridge_request(SubmitIngressRequest {
            ingress_kind: "channel".to_owned(),
            adapter_id: "feishu.default".to_owned(),
            external_message_id: Some("unified-grpc-message".to_owned()),
            external_thread_id: "unified-grpc-thread".to_owned(),
            external_user_id: Some("unified-grpc-user".to_owned()),
            text: "hello channel".to_owned(),
            attachments_json: Some("[]".to_owned()),
            skill_names: vec![],
        }))
        .await?
        .into_inner();
    assert_eq!(channel.ingress_kind, "channel");
    let Some(submit_ingress_reply::Result::ChannelResult(channel)) = channel.result else {
        panic!("expected channel result");
    };
    assert_eq!(channel.binding_state, "REVIEW_NEEDED");
    assert!(!channel.ingress_diagnostic_id.is_empty());

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_unified_ingress_maps_validation_and_delegated_errors() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut channels = ChannelControlClient::connect(endpoint.clone()).await?;

    let invalid = channels
        .submit_ingress(SubmitIngressRequest {
            ingress_kind: "gateway".to_owned(),
            adapter_id: "gateway.loopback".to_owned(),
            external_message_id: Some("forbidden".to_owned()),
            external_thread_id: "thread-invalid".to_owned(),
            external_user_id: None,
            text: "must fail".to_owned(),
            attachments_json: None,
            skill_names: vec![],
        })
        .await
        .expect_err("gateway message id must be rejected");
    assert_eq!(invalid.code(), tonic::Code::InvalidArgument);

    let unknown = channels
        .submit_ingress(bridge_request(SubmitIngressRequest {
            ingress_kind: "future".to_owned(),
            adapter_id: "gateway.loopback".to_owned(),
            external_message_id: None,
            external_thread_id: "thread-no-side-effect".to_owned(),
            external_user_id: None,
            text: "must fail".to_owned(),
            attachments_json: None,
            skill_names: vec![],
        }))
        .await
        .expect_err("unknown ingress kind must be rejected");
    assert_eq!(unknown.code(), tonic::Code::PermissionDenied);
    assert_eq!(unknown.message(), "channel.bridge.channel_only");

    let valid_after_invalid = channels
        .submit_ingress(SubmitIngressRequest {
            ingress_kind: "gateway".to_owned(),
            adapter_id: "gateway.loopback".to_owned(),
            external_message_id: None,
            external_thread_id: "thread-no-side-effect".to_owned(),
            external_user_id: None,
            text: "first valid turn".to_owned(),
            attachments_json: None,
            skill_names: vec![],
        })
        .await?
        .into_inner();
    let Some(submit_ingress_reply::Result::GatewayResult(valid_after_invalid)) =
        valid_after_invalid.result
    else {
        panic!("expected gateway result");
    };
    assert!(valid_after_invalid.created_session);

    let missing_gateway = channels
        .submit_ingress(SubmitIngressRequest {
            ingress_kind: "gateway".to_owned(),
            adapter_id: "gateway.missing".to_owned(),
            external_message_id: None,
            external_thread_id: "thread-missing".to_owned(),
            external_user_id: None,
            text: "must fail".to_owned(),
            attachments_json: None,
            skill_names: vec![],
        })
        .await
        .expect_err("missing gateway must remain not found");
    assert_eq!(missing_gateway.code(), tonic::Code::NotFound);

    channels
        .list_channels(zen_agent_proto::control::ListChannelsRequest {})
        .await?;
    let disabled_channel = channels
        .submit_ingress(bridge_request(SubmitIngressRequest {
            ingress_kind: "channel".to_owned(),
            adapter_id: "feishu.default".to_owned(),
            external_message_id: Some("disabled-message".to_owned()),
            external_thread_id: "disabled-thread".to_owned(),
            external_user_id: Some("disabled-user".to_owned()),
            text: "must fail".to_owned(),
            attachments_json: Some("[]".to_owned()),
            skill_names: vec![],
        }))
        .await
        .expect_err("disabled channel must remain a precondition failure");
    assert_eq!(disabled_channel.code(), tonic::Code::FailedPrecondition);

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[test]
fn grpc_unified_ingress_is_transport_mapping_only() {
    let source = include_str!("../src/grpc/channel_stewardship_control.rs");
    let body = source
        .split("async fn submit_ingress(")
        .nth(1)
        .and_then(|tail| tail.split("async fn submit_pairing_code(").next())
        .expect("ChannelControl::submit_ingress body");

    assert_eq!(body.matches(".submit_ingress(").count(), 1);
    assert!(body.contains("zen_agent_app::SubmitIngressRequest"));
    assert!(body.contains("SubmitIngressResult::Gateway"));
    assert!(body.contains("SubmitIngressResult::Channel"));
    for forbidden in [
        ".submit_gateway_prompt(",
        ".submit_channel_ingress(",
        "gateway.loopback",
        "feishu.default",
        "get_gateway",
        "get_channel_by_adapter_id",
        "task_store",
        "channel_traces",
    ] {
        assert!(
            !body.contains(forbidden),
            "transport owns forbidden logic: {forbidden}"
        );
    }
}
#[tokio::test]
async fn shared_client_unified_ingress_round_trips_both_route_results() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;

    let gateway = zen_agent_client::submit_ingress(
        endpoint.clone(),
        zen_agent_client::UnifiedIngressRequest {
            ingress_kind: zen_agent_client::IngressKind::Gateway,
            adapter_id: "gateway.loopback".to_owned(),
            external_message_id: None,
            external_thread_id: "shared-client-gateway".to_owned(),
            external_user_id: None,
            text: "hello through shared client".to_owned(),
            attachments_json: None,
            skill_names: vec!["skill.safe-execution".to_owned()],
        },
    )
    .await?;
    let zen_agent_client::UnifiedIngressResult::Gateway(gateway) = gateway.result else {
        panic!("expected gateway result");
    };
    assert!(gateway.created_session);
    assert_eq!(gateway.applied_skills, ["skill.safe-execution"]);

    let mut channels = ChannelControlClient::connect(endpoint.clone()).await?;
    channels
        .set_channel_enabled(zen_agent_proto::control::SetChannelEnabledRequest {
            adapter_id: "email.default".to_owned(),
            enabled: true,
        })
        .await?;
    let channel = zen_agent_client::submit_ingress_with_service_client(
        &mut channels,
        zen_agent_client::UnifiedIngressRequest {
            ingress_kind: zen_agent_client::IngressKind::Channel,
            adapter_id: "email.default".to_owned(),
            external_message_id: Some("shared-client-message".to_owned()),
            external_thread_id: "shared-client-thread".to_owned(),
            external_user_id: Some("shared-client-user@example.test".to_owned()),
            text: "hello channel through shared client".to_owned(),
            attachments_json: Some("[]".to_owned()),
            skill_names: vec![],
        },
        bridge_request(()).metadata().clone(),
    )
    .await?;
    let zen_agent_client::UnifiedIngressResult::Channel(channel) = channel.result else {
        panic!("expected channel result");
    };
    assert_eq!(channel.binding_state, "REVIEW_NEEDED");
    assert!(!channel.ingress_diagnostic_id.is_empty());

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_gateway_submit_reuses_session_binding() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut extensions = ExtensionControlClient::connect(endpoint.clone()).await?;

    let first = extensions
        .submit_gateway_prompt(SubmitGatewayPromptRequest {
            gateway_name: "gateway.loopback".to_owned(),
            external_thread_id: "thread-1".to_owned(),
            prompt_text: "hello from gateway".to_owned(),
            skill_names: vec!["skill.safe-execution".to_owned()],
        })
        .await?
        .into_inner();
    let second = extensions
        .submit_gateway_prompt(SubmitGatewayPromptRequest {
            gateway_name: "gateway.loopback".to_owned(),
            external_thread_id: "thread-1".to_owned(),
            prompt_text: "second turn".to_owned(),
            skill_names: vec![],
        })
        .await?
        .into_inner();

    assert!(first.created_session);
    assert!(!second.created_session);
    assert_eq!(first.session_id, second.session_id);

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_channel_control_lists_binds_and_tests_channels() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut client = ChannelControlClient::connect(endpoint.clone()).await?;

    let list = client
        .list_channels(zen_agent_proto::control::ListChannelsRequest {})
        .await?
        .into_inner();
    assert!(list
        .channels
        .iter()
        .any(|channel| channel.adapter_id == "feishu.default"));

    let enabled = client
        .set_channel_enabled(zen_agent_proto::control::SetChannelEnabledRequest {
            adapter_id: "feishu.default".to_owned(),
            enabled: true,
        })
        .await?
        .into_inner();
    assert_eq!(enabled.channel.unwrap().state, "ENABLED");

    let test = client
        .test_channel(zen_agent_proto::control::TestChannelRequest {
            adapter_id: "feishu.default".to_owned(),
        })
        .await?
        .into_inner();
    assert_eq!(test.status, "CONTRACT_READY");

    let submit = client
        .submit_channel_ingress(bridge_request(SubmitChannelIngressRequest {
            adapter_id: "feishu.default".to_owned(),
            external_message_id: "m1".to_owned(),
            external_thread_id: "thread-1".to_owned(),
            external_user_id: "user-1".to_owned(),
            text: "hello via grpc channel".to_owned(),
            attachments_json: "[]".to_owned(),
            skill_names: vec![],
        }))
        .await?
        .into_inner();
    assert_eq!(submit.binding_state, "REVIEW_NEEDED");
    assert!(submit.task_id.is_empty());

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn channeld_feishu_callback_bridge_matches_http_challenge_semantics() -> Result<()> {
    let (endpoint, config, shutdown_tx, server_task) = spawn_test_server_with_config().await?;
    seed_grpc_feishu_callback_config(&config).await?;
    let mut client = ChannelControlClient::connect(endpoint).await?;

    client
        .set_channel_enabled(zen_agent_proto::control::SetChannelEnabledRequest {
            adapter_id: "feishu.default".to_owned(),
            enabled: true,
        })
        .await?;

    let reply = client
        .forward_feishu_callback(bridge_request(zen_agent_proto::control::ForwardFeishuCallbackRequest {
            adapter_id: "feishu.default".to_owned(),
            body: br#"{"type":"url_verification","token":"fixture-token","challenge":"challenge-grpc"}"#.to_vec(),
            received_at_rfc3339: time::OffsetDateTime::now_utc()
                .format(&time::format_description::well_known::Rfc3339)?,
            remote_addr_summary: "127.0.0.1".to_owned(),
            ..Default::default()
        }))
        .await?
        .into_inner();

    assert_eq!(reply.http_status, 200);
    assert_eq!(
        std::str::from_utf8(&reply.response_body)?,
        r#"{"challenge":"challenge-grpc"}"#
    );
    assert_eq!(reply.reason_code, "channel.feishu.callback.accepted");
    assert_eq!(
        reply.redaction_marker,
        "redacted:channeld-feishu-callback:v1"
    );

    let rendered = format!("{reply:?}");
    assert!(!rendered.contains("fixture-token"));
    assert!(!rendered.contains("tenant_access_token"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn channeld_feishu_callback_bridge_uses_service_owned_verification() -> Result<()> {
    let (endpoint, config, shutdown_tx, server_task) = spawn_test_server_with_config().await?;
    seed_grpc_feishu_callback_config(&config).await?;
    let mut client = ChannelControlClient::connect(endpoint).await?;

    client
        .set_channel_enabled(zen_agent_proto::control::SetChannelEnabledRequest {
            adapter_id: "feishu.default".to_owned(),
            enabled: true,
        })
        .await?;

    let reply = client
        .forward_feishu_callback(bridge_request(zen_agent_proto::control::ForwardFeishuCallbackRequest {
            adapter_id: "feishu.default".to_owned(),
            body: br#"{"type":"url_verification","token":"wrong-token","challenge":"secret-challenge"}"#.to_vec(),
            received_at_rfc3339: time::OffsetDateTime::now_utc()
                .format(&time::format_description::well_known::Rfc3339)?,
            remote_addr_summary: "127.0.0.1".to_owned(),
            ..Default::default()
        }))
        .await?
        .into_inner();

    assert_eq!(reply.http_status, 400);
    assert_eq!(reply.reason_code, "channel.feishu.callback.invalid");
    let rendered = format!("{reply:?}");
    assert!(!rendered.contains("wrong-token"));
    assert!(!rendered.contains("secret-challenge"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn channeld_feishu_callback_bridge_rejects_oversized_body_without_logging_payload(
) -> Result<()> {
    let (endpoint, config, shutdown_tx, server_task) = spawn_test_server_with_config().await?;
    seed_grpc_feishu_callback_config(&config).await?;
    let mut client = ChannelControlClient::connect(endpoint).await?;
    let body = vec![b'x'; 256 * 1024 + 1];

    let reply = client
        .forward_feishu_callback(bridge_request(zen_agent_proto::control::ForwardFeishuCallbackRequest {
            adapter_id: "feishu.default".to_owned(),
            body,
            received_at_rfc3339: time::OffsetDateTime::now_utc()
                .format(&time::format_description::well_known::Rfc3339)?,
            remote_addr_summary: "127.0.0.1".to_owned(),
            ..Default::default()
        }))
        .await?
        .into_inner();

    assert_eq!(reply.http_status, 413);
    assert_eq!(reply.reason_code, "channel.feishu.body.too_large");
    assert!(std::str::from_utf8(&reply.response_body)?.contains("channel.feishu.body.too_large"));
    assert!(!format!("{reply:?}").contains(&"x".repeat(128)));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn channeld_email_unified_ingress_matches_legacy_channel_rpc() -> Result<()> {
    let (unified_endpoint, unified_shutdown_tx, unified_server_task) = spawn_test_server().await?;
    let (legacy_endpoint, legacy_shutdown_tx, legacy_server_task) = spawn_test_server().await?;
    let mut unified_control = ChannelControlClient::connect(unified_endpoint.clone()).await?;
    let mut legacy_control = ChannelControlClient::connect(legacy_endpoint.clone()).await?;

    for client in [&mut unified_control, &mut legacy_control] {
        client
            .set_channel_enabled(zen_agent_proto::control::SetChannelEnabledRequest {
                adapter_id: "email.default".to_owned(),
                enabled: true,
            })
            .await?;
    }

    let mut official = zen_agent_channeld::client::ChanneldServiceClient::connect(
        &zen_agent_channeld::config::ServiceBridgeConfig {
            grpc_endpoint: unified_endpoint,
            channel_bridge_secret_ref: Some(bridge_secret_ref()),
            connect_timeout_ms: 1_000,
            request_timeout_ms: 2_000,
        },
    )
    .await?;
    let unified = official
        .submit_ingress(zen_agent_client::UnifiedIngressRequest {
            ingress_kind: zen_agent_client::IngressKind::Channel,
            adapter_id: "email.default".to_owned(),
            external_message_id: Some("email-m4-parity".to_owned()),
            external_thread_id: "email-thread-m4-parity".to_owned(),
            external_user_id: Some("email-user-m4@example.test".to_owned()),
            text: "hello from fixture email poll bridge".to_owned(),
            attachments_json: Some("[]".to_owned()),
            skill_names: vec![],
        })
        .await?;
    let zen_agent_client::UnifiedIngressResult::Channel(unified) = unified.result else {
        panic!("expected channel result");
    };

    let legacy = legacy_control
        .submit_channel_ingress(bridge_request(SubmitChannelIngressRequest {
            adapter_id: "email.default".to_owned(),
            external_message_id: "email-m4-parity".to_owned(),
            external_thread_id: "email-thread-m4-parity".to_owned(),
            external_user_id: "email-user-m4@example.test".to_owned(),
            text: "hello from fixture email poll bridge".to_owned(),
            attachments_json: "[]".to_owned(),
            skill_names: vec![],
        }))
        .await?
        .into_inner();

    assert_eq!(unified.binding_state, legacy.binding_state);
    assert_eq!(unified.created_session, legacy.created_session);
    assert_eq!(unified.duplicate_ingress, legacy.duplicate_ingress);
    assert_eq!(unified.task_lifecycle_state, legacy.task_lifecycle_state);
    assert_eq!(unified.task_id.is_empty(), legacy.task_id.is_empty());
    assert!(!unified.ingress_diagnostic_id.is_empty());
    assert!(!legacy.ingress_diagnostic_id.is_empty());

    let rendered = format!("{unified:?}{legacy:?}");
    assert!(!rendered.contains("raw_payload"));
    assert!(!rendered.contains("tenant_access_token"));
    assert!(!rendered.contains("Bearer "));

    let _ = unified_shutdown_tx.send(());
    let _ = legacy_shutdown_tx.send(());
    unified_server_task.await??;
    legacy_server_task.await??;
    Ok(())
}
#[tokio::test]
async fn channeld_unified_ingress_runtime_error_is_classified_and_redacted() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut official = zen_agent_channeld::client::ChanneldServiceClient::connect(
        &zen_agent_channeld::config::ServiceBridgeConfig {
            grpc_endpoint: endpoint,
            channel_bridge_secret_ref: Some(bridge_secret_ref()),
            connect_timeout_ms: 1_000,
            request_timeout_ms: 2_000,
        },
    )
    .await?;

    let error = official
        .submit_ingress(zen_agent_client::UnifiedIngressRequest {
            ingress_kind: zen_agent_client::IngressKind::Channel,
            adapter_id: "email.disabled".to_owned(),
            external_message_id: Some("email-m4-runtime-error".to_owned()),
            external_thread_id: "email-thread-m4-runtime-error".to_owned(),
            external_user_id: Some("email-user-m4@example.test".to_owned()),
            text: "Bearer runtime-secret-must-not-leak".to_owned(),
            attachments_json: Some(r#"[{"secret":"raw-attachment"}]"#.to_owned()),
            skill_names: vec![],
        })
        .await
        .expect_err("disabled adapter should return a SubmitIngress runtime error");

    let error_chain = format!("{error:#}");
    assert!(error_chain.contains("channeld service bridge submit_ingress failed"));
    let summary = zen_agent_channeld::client::classify_bridge_error(&error);
    assert!(!summary.retryable);
    assert_eq!(summary.reason_code, "channeld.service.failed");
    assert_eq!(
        summary.redaction_marker,
        "redacted:channeld-service-bridge:v1"
    );
    let rendered = format!("{summary:?}{error_chain}");
    for forbidden in [
        "runtime-secret-must-not-leak",
        "raw-attachment",
        "email-user-m4@example.test",
        "Bearer ",
        "tenant_access_token",
    ] {
        assert!(
            !rendered.contains(forbidden),
            "runtime error leaked {forbidden}"
        );
    }

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
#[tokio::test]
async fn grpc_channel_feishu_transport_check_records_latest_evidence() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) =
        spawn_test_server_without_background_scheduler().await?;
    let mut client = ChannelControlClient::connect(endpoint).await?;

    let reply = client
        .run_feishu_transport_check(zen_agent_proto::control::RunFeishuTransportCheckRequest {
            adapter_id: "feishu.default".to_owned(),
            operator_id: "operator:test".to_owned(),
        })
        .await?
        .into_inner();
    let check = reply.check.expect("check snapshot");

    assert_eq!(check.adapter_id, "feishu.default");
    assert_eq!(check.reason_code, "channel.feishu.delivery.config_missing");
    assert_eq!(check.redaction_marker, "redacted:feishu-transport-check:v1");
    let rendered = format!("{check:?}");
    assert!(!rendered.contains("tenant_access_token"));
    assert!(!rendered.contains("fixture-app-secret"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn feishu_transport_check_uses_service_owned_transport_without_delivery_side_effects(
) -> Result<()> {
    let (endpoint, config, shutdown_tx, server_task) =
        spawn_test_server_with_feishu_transport_check().await?;
    let service = RuntimeTestBuilder::sqlite()
        .with_database_url(fixture_database_url(&config.database_url).await?)
        .with_workspace_root(config.workspace_root.clone())
        .build_app()
        .await?;
    service.channel().ensure_builtin_channel_seeds().await?;
    service
        .channel()
        .enable_channel_by_adapter_id("feishu.default")
        .await?;
    service
        .channel()
        .upsert_feishu_channel_config(feishu_delivery_config("feishu.default"))
        .await?;

    let mut client = ChannelControlClient::connect(endpoint).await?;
    let reply = client
        .run_feishu_transport_check(zen_agent_proto::control::RunFeishuTransportCheckRequest {
            adapter_id: "feishu.default".to_owned(),
            operator_id: "operator:test".to_owned(),
        })
        .await?
        .into_inner();
    let check = reply.check.expect("check snapshot");

    assert_eq!(check.adapter_id, "feishu.default");
    assert_eq!(check.state, "ready");
    assert_eq!(check.reason_code, "channel.feishu.delivery.ready");
    assert_eq!(check.redaction_marker, "redacted:feishu-transport-check:v1");

    let attempts = client
        .list_channel_delivery_attempts(
            zen_agent_proto::control::ListChannelDeliveryAttemptsRequest { limit: 10 },
        )
        .await?
        .into_inner();
    assert!(
        attempts.attempts.is_empty(),
        "feishu check must not queue or send delivery attempts"
    );

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[test]
fn grpc_feishu_transport_check_does_not_construct_scripted_transport_inline() -> Result<()> {
    let source = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join("grpc")
            .join("channel_stewardship_control.rs"),
    )?;
    let method = source
        .split("async fn run_feishu_transport_check")
        .nth(1)
        .expect("run_feishu_transport_check method")
        .split("impl CompatibilityControl")
        .next()
        .expect("method body section");

    assert!(!method.contains("ScriptedFeishuHttpClient::new()"));
    assert!(!method.contains("StaticFeishuOutboundSecretResolver::new()"));
    Ok(())
}

#[tokio::test]
async fn channel_delivery_ticker_is_disabled_by_default() -> Result<()> {
    let (endpoint, _config, shutdown_tx, server_task) = spawn_test_server_with_config().await?;
    let mut client = ChannelControlClient::connect(endpoint.clone()).await?;
    seed_email_channel_flow_via_grpc(
        &mut client,
        "ticker-default@example.com",
        "ticker-default",
        "ticker-default-disabled-msg",
        "produce an auto queued completion",
        "ticker disabled smoke",
    )
    .await?;

    tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    let attempts = client
        .list_channel_delivery_attempts(
            zen_agent_proto::control::ListChannelDeliveryAttemptsRequest { limit: 10 },
        )
        .await?
        .into_inner();

    assert!(attempts
        .attempts
        .iter()
        .any(|attempt| attempt.state == "QUEUED"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn channel_delivery_ticker_sends_due_email_attempts_when_enabled() -> Result<()> {
    let (endpoint, _config, shutdown_tx, server_task) =
        spawn_test_server_with_channel_delivery_ticker().await?;
    let mut client = ChannelControlClient::connect(endpoint.clone()).await?;
    seed_email_channel_flow_via_grpc(
        &mut client,
        "ticker-email@example.com",
        "ticker-email",
        "ticker-email-enabled-msg",
        "produce an auto queued completion",
        "ticker enabled smoke",
    )
    .await?;

    let mut sent = false;
    for _ in 0..20 {
        let attempts = client
            .list_channel_delivery_attempts(
                zen_agent_proto::control::ListChannelDeliveryAttemptsRequest { limit: 10 },
            )
            .await?
            .into_inner();
        if attempts
            .attempts
            .iter()
            .any(|attempt| attempt.state == "SENT")
        {
            sent = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }

    assert!(
        sent,
        "enabled ticker should send due email delivery attempt"
    );

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn channel_delivery_ticker_sends_due_feishu_attempts_when_enabled() -> Result<()> {
    let (endpoint, _config, shutdown_tx, server_task) =
        spawn_test_server_with_feishu_channel_delivery_ticker().await?;
    let mut client = ChannelControlClient::connect(endpoint.clone()).await?;
    client
        .approve_channel_binding(zen_agent_proto::control::ApproveChannelBindingRequest {
            adapter_id: "feishu.default".to_owned(),
            external_user_id: "ou_ticker_feishu_user".to_owned(),
            external_thread_id: "oc_ticker_feishu_chat".to_owned(),
            workspace_id: "default".to_owned(),
            session_id: String::new(),
            reason: "feishu ticker enabled smoke".to_owned(),
            operator_id: "operator:test".to_owned(),
        })
        .await?;
    client
        .submit_channel_ingress(bridge_request(SubmitChannelIngressRequest {
            adapter_id: "feishu.default".to_owned(),
            external_message_id: "ticker-feishu-enabled-msg".to_owned(),
            external_thread_id: "oc_ticker_feishu_chat".to_owned(),
            external_user_id: "ou_ticker_feishu_user".to_owned(),
            text: "produce an auto queued feishu completion".to_owned(),
            attachments_json: "[]".to_owned(),
            skill_names: vec![],
        }))
        .await?;

    let mut sent = false;
    for _ in 0..20 {
        let attempts = client
            .list_channel_delivery_attempts(
                zen_agent_proto::control::ListChannelDeliveryAttemptsRequest { limit: 10 },
            )
            .await?
            .into_inner();
        if attempts
            .attempts
            .iter()
            .any(|attempt| attempt.state == "SENT")
        {
            sent = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }

    assert!(
        sent,
        "enabled ticker should send due feishu delivery attempt"
    );

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn channel_delivery_ticker_uses_worker_lease_status() -> Result<()> {
    let (endpoint, _config, shutdown_tx, server_task) =
        spawn_test_server_with_channel_delivery_ticker().await?;
    let mut client = ChannelControlClient::connect(endpoint.clone()).await?;
    seed_email_channel_flow_via_grpc(
        &mut client,
        "ticker-status@example.com",
        "ticker-status-thread",
        "ticker-status-msg",
        "produce an auto queued completion",
        "ticker worker status smoke",
    )
    .await?;

    let mut status = None;
    for _ in 0..30 {
        let reply = client
            .get_channel_delivery_worker_status(GetChannelDeliveryWorkerStatusRequest {})
            .await?
            .into_inner();
        if let Some(snapshot) = reply.status {
            if snapshot.lease_acquired || !snapshot.holder_summary.is_empty() {
                status = Some(snapshot);
                break;
            }
            status = Some(snapshot);
        }
        if status
            .as_ref()
            .is_some_and(|snapshot| !snapshot.last_tick_result_summary.is_empty())
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }

    let status = status.expect("worker status snapshot should exist");
    assert!(status.enabled);
    assert_eq!(status.lease_name, "channel_delivery_worker");
    assert!(status.holder_summary.is_empty() || status.holder_summary.starts_with("holder:***"));
    assert!(!status.contention_state.is_empty());
    assert!(!status.holder_summary.contains("ticker-status"));
    assert!(!status.last_tick_result_summary.contains("raw_response"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_channel_binding_review_blocks_then_approves_ingress() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut client = ChannelControlClient::connect(endpoint.clone()).await?;

    client
        .set_channel_enabled(zen_agent_proto::control::SetChannelEnabledRequest {
            adapter_id: "feishu.default".to_owned(),
            enabled: true,
        })
        .await?;

    let blocked = client
        .submit_channel_ingress(bridge_request(SubmitChannelIngressRequest {
            adapter_id: "feishu.default".to_owned(),
            external_message_id: "grpc-review-m1".to_owned(),
            external_thread_id: "grpc-review-thread".to_owned(),
            external_user_id: "grpc-review-user".to_owned(),
            text: "needs binding review".to_owned(),
            attachments_json: "[]".to_owned(),
            skill_names: vec![],
        }))
        .await?
        .into_inner();
    assert_eq!(blocked.binding_state, "REVIEW_NEEDED");
    assert!(blocked.task_id.is_empty());

    client
        .approve_channel_binding(zen_agent_proto::control::ApproveChannelBindingRequest {
            adapter_id: "feishu.default".to_owned(),
            external_user_id: "grpc-review-user".to_owned(),
            external_thread_id: "grpc-review-thread".to_owned(),
            workspace_id: "default".to_owned(),
            session_id: String::new(),
            reason: "approved by grpc smoke".to_owned(),
            operator_id: "operator:test".to_owned(),
        })
        .await?;

    let accepted = client
        .submit_channel_ingress(bridge_request(SubmitChannelIngressRequest {
            adapter_id: "feishu.default".to_owned(),
            external_message_id: "grpc-review-m2".to_owned(),
            external_thread_id: "grpc-review-thread".to_owned(),
            external_user_id: "grpc-review-user".to_owned(),
            text: "accepted after review".to_owned(),
            attachments_json: "[]".to_owned(),
            skill_names: vec![],
        }))
        .await?
        .into_inner();
    assert_eq!(accepted.binding_state, "ACTIVE");
    assert!(!accepted.task_id.is_empty());

    let diagnostics = client
        .list_channel_ingress_diagnostics(
            zen_agent_proto::control::ListChannelIngressDiagnosticsRequest {
                adapter_id: "feishu.default".to_owned(),
                limit: 10,
            },
        )
        .await?
        .into_inner();
    assert!(!diagnostics.diagnostics.is_empty());

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_channel_delivery_tick_reports_retry_and_degraded_diagnostics() -> Result<()> {
    let (endpoint, config, shutdown_tx, server_task) = spawn_test_server_with_config().await?;
    let service = RuntimeTestBuilder::sqlite()
        .with_database_url(fixture_database_url(&config.database_url).await?)
        .with_workspace_root(config.workspace_root.clone())
        .build_app()
        .await?;
    service.channel().ensure_builtin_channel_seeds().await?;
    service
        .channel()
        .enable_channel_by_adapter_id("email.default")
        .await?;
    let session = service.session().start_session().await?;
    service
        .channel()
        .approve_channel_binding(ChannelBindingReviewRequest {
            adapter_id: "email.default".to_owned(),
            external_user_id: "grpc@example.com".to_owned(),
            external_thread_id: "subject:grpc-retry".to_owned(),
            workspace_id: "default".to_owned(),
            session_id: Some(session.session_id.clone()),
            reason: "approved by grpc delivery smoke".to_owned(),
            operator_id: "operator:test".to_owned(),
        })
        .await?;

    service
        .channel()
        .queue_channel_assistant_response(&session.session_id, "simulate:render-failure".to_owned())
        .await?;

    let mut client = ChannelControlClient::connect(endpoint.clone()).await?;
    let tick1 = client
        .tick_channel_delivery(TickChannelDeliveryRequest { limit: 10 })
        .await?
        .into_inner();
    assert_eq!(tick1.processed_attempts, 1);
    assert_eq!(tick1.retry_scheduled, 1);

    let _ = client
        .tick_channel_delivery(TickChannelDeliveryRequest { limit: 10 })
        .await?;
    let tick3 = client
        .tick_channel_delivery(TickChannelDeliveryRequest { limit: 10 })
        .await?
        .into_inner();
    assert_eq!(tick3.degraded, 1);

    let attempts = client
        .list_channel_delivery_attempts(
            zen_agent_proto::control::ListChannelDeliveryAttemptsRequest { limit: 10 },
        )
        .await?
        .into_inner();
    assert!(attempts
        .attempts
        .iter()
        .any(|attempt| attempt.state == "DEGRADED"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_email_transport_poll_and_send_surface_pilot_diagnostics() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut client = ChannelControlClient::connect(endpoint.clone()).await?;

    client
        .set_channel_enabled(zen_agent_proto::control::SetChannelEnabledRequest {
            adapter_id: "email.default".to_owned(),
            enabled: true,
        })
        .await?;

    let test = client
        .test_channel_transport(TestChannelTransportRequest {
            adapter_id: "email.default".to_owned(),
        })
        .await?
        .into_inner();
    assert_eq!(test.status, "PILOT_READY");

    let poll = client
        .poll_channel_transport(PollChannelTransportRequest {
            adapter_id: "email.default".to_owned(),
            cursor: String::new(),
            limit: 10,
        })
        .await?
        .into_inner();
    assert_eq!(poll.polled_messages, 1);
    assert_eq!(poll.review_needed, 1);
    assert_eq!(poll.next_cursor, "fixture-mail-2");

    let tick = client
        .tick_channel_transport_delivery(TickChannelTransportDeliveryRequest {
            adapter_id: "email.default".to_owned(),
            limit: 10,
        })
        .await?
        .into_inner();
    assert_eq!(tick.processed_attempts, 0);

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_stewardship_control_lists_explains_and_cancels_followups() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut sessions =
        zen_agent_proto::control::session_control_client::SessionControlClient::connect(
            endpoint.clone(),
        )
        .await?;
    let session = sessions
        .start_session(zen_agent_proto::control::StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();

    let mut stewardship =
        zen_agent_proto::control::stewardship_control_client::StewardshipControlClient::connect(
            endpoint.clone(),
        )
        .await?;
    let goal = stewardship
        .create_stewardship_goal(zen_agent_proto::control::CreateStewardshipGoalRequest {
            title: "Track reply".to_owned(),
            success_criteria: "Draft after reply.".to_owned(),
            stewardship_scope: "Draft only.".to_owned(),
        })
        .await?
        .into_inner()
        .goal
        .expect("goal");
    let follow_up = stewardship
        .create_follow_up(zen_agent_proto::control::CreateFollowUpRequest {
            goal_id: goal.goal_id.clone(),
            session_id: session.session_id.clone(),
            action_summary: "Prepare draft".to_owned(),
        })
        .await?
        .into_inner()
        .follow_up
        .expect("follow-up");
    let explanation = stewardship
        .explain_follow_up(zen_agent_proto::control::ExplainFollowUpRequest {
            follow_up_task_id: follow_up.follow_up_task_id.clone(),
        })
        .await?
        .into_inner();
    assert!(explanation.explanation.contains("Track reply"));

    let canceled = stewardship
        .cancel_follow_up(zen_agent_proto::control::CancelFollowUpRequest {
            follow_up_task_id: follow_up.follow_up_task_id.clone(),
            reason: "operator canceled".to_owned(),
        })
        .await?
        .into_inner()
        .follow_up
        .expect("canceled");
    assert_eq!(canceled.state, "CANCELED");

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_stewardship_control_creates_lists_gets_and_cancels_schedule_intents() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut stewardship =
        zen_agent_proto::control::stewardship_control_client::StewardshipControlClient::connect(
            endpoint.clone(),
        )
        .await?;
    let goal = stewardship
        .create_stewardship_goal(zen_agent_proto::control::CreateStewardshipGoalRequest {
            title: "Daily report".to_owned(),
            success_criteria: "Draft daily report.".to_owned(),
            stewardship_scope: "schedule".to_owned(),
        })
        .await?
        .into_inner()
        .goal
        .expect("goal");

    let intent = stewardship
        .create_schedule_intent(zen_agent_proto::control::CreateScheduleIntentRequest {
            workspace_id: "default".to_owned(),
            goal_id: goal.goal_id,
            natural_language: "daily at 09:00 UTC draft project report".to_owned(),
            target_channel_id: String::new(),
            allowed_tools: vec!["native.fs.read".to_owned()],
            required_autonomy_level: "OBSERVE_ONLY".to_owned(),
        })
        .await?
        .into_inner()
        .intent
        .expect("intent");
    assert_eq!(intent.recurrence_summary, "DAILY 09:00");
    assert!(!intent.watch_trigger_created);
    assert!(!intent.next_due_at.is_empty());

    let listed = stewardship
        .list_schedule_intents(zen_agent_proto::control::ListScheduleIntentsRequest {
            workspace_id: "default".to_owned(),
            state: String::new(),
            limit: 10,
        })
        .await?
        .into_inner();
    assert_eq!(listed.intents.len(), 1);

    let fetched = stewardship
        .get_schedule_intent(zen_agent_proto::control::GetScheduleIntentRequest {
            schedule_intent_id: intent.schedule_intent_id.clone(),
        })
        .await?
        .into_inner()
        .intent
        .expect("fetched");
    assert_eq!(fetched.schedule_intent_id, intent.schedule_intent_id);

    let canceled = stewardship
        .cancel_schedule_intent(zen_agent_proto::control::CancelScheduleIntentRequest {
            schedule_intent_id: intent.schedule_intent_id,
            reason: "operator canceled".to_owned(),
        })
        .await?
        .into_inner()
        .intent
        .expect("canceled");
    assert_eq!(canceled.state, "CANCELED");

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_stewardship_previews_rejects_and_lists_upcoming_schedules() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut stewardship =
        zen_agent_proto::control::stewardship_control_client::StewardshipControlClient::connect(
            endpoint.clone(),
        )
        .await?;
    let goal = stewardship
        .create_stewardship_goal(zen_agent_proto::control::CreateStewardshipGoalRequest {
            title: "Daily report".to_owned(),
            success_criteria: "Draft daily report.".to_owned(),
            stewardship_scope: "schedule".to_owned(),
        })
        .await?
        .into_inner()
        .goal
        .expect("goal");
    let intent = stewardship
        .create_schedule_intent(zen_agent_proto::control::CreateScheduleIntentRequest {
            workspace_id: "default".to_owned(),
            goal_id: goal.goal_id,
            natural_language: "daily at 09:00 UTC draft project report".to_owned(),
            target_channel_id: String::new(),
            allowed_tools: vec!["native.fs.read".to_owned()],
            required_autonomy_level: "OBSERVE_ONLY".to_owned(),
        })
        .await?
        .into_inner()
        .intent
        .expect("intent");

    let preview = stewardship
        .preview_schedule(zen_agent_proto::control::PreviewScheduleRequest {
            schedule_intent_id: intent.schedule_intent_id.clone(),
            now: "2026-05-17T08:00:00Z".to_owned(),
        })
        .await?
        .into_inner()
        .preview
        .expect("preview");
    assert_eq!(preview.side_effects, "none");
    assert_eq!(preview.reason_code, "schedule.preview.ready");

    let rejected = stewardship
        .reject_schedule_intent(zen_agent_proto::control::RejectScheduleIntentRequest {
            schedule_intent_id: intent.schedule_intent_id.clone(),
            review_note: "operator rejected from grpc".to_owned(),
        })
        .await?
        .into_inner()
        .intent
        .expect("rejected");
    assert_eq!(rejected.review_state, "REJECTED");

    let upcoming = stewardship
        .list_upcoming_schedules(zen_agent_proto::control::ListUpcomingSchedulesRequest {
            workspace_id: "default".to_owned(),
            now: "2026-05-17T08:00:00Z".to_owned(),
            limit: 10,
        })
        .await?
        .into_inner();
    assert_eq!(upcoming.previews.len(), 1);
    assert_eq!(
        upcoming.previews[0].schedule_intent_id,
        intent.schedule_intent_id
    );
    assert_eq!(upcoming.previews[0].redaction_marker, "names_only");

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_autonomy_control_grants_revokes_and_audits_delegations() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut sessions =
        zen_agent_proto::control::session_control_client::SessionControlClient::connect(
            endpoint.clone(),
        )
        .await?;
    let session = sessions
        .start_session(zen_agent_proto::control::StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    let mut stewardship =
        zen_agent_proto::control::stewardship_control_client::StewardshipControlClient::connect(
            endpoint.clone(),
        )
        .await?;
    let goal = stewardship
        .create_stewardship_goal(zen_agent_proto::control::CreateStewardshipGoalRequest {
            title: "Track reply".to_owned(),
            success_criteria: "Draft after reply.".to_owned(),
            stewardship_scope: "Draft only.".to_owned(),
        })
        .await?
        .into_inner()
        .goal
        .expect("goal");

    let mut autonomy =
        zen_agent_proto::control::autonomy_control_client::AutonomyControlClient::connect(
            endpoint.clone(),
        )
        .await?;
    autonomy
        .set_autonomy_level(zen_agent_proto::control::SetAutonomyLevelRequest {
            workspace_id: "default".to_owned(),
            level: "SCOPED_AUTO_ACTION".to_owned(),
        })
        .await?;
    let scope = autonomy
        .grant_delegation_scope(zen_agent_proto::control::GrantDelegationScopeRequest {
            workspace_id: "default".to_owned(),
            goal_id: goal.goal_id.clone(),
            autonomy_level: "SCOPED_AUTO_ACTION".to_owned(),
            allowed_actions: vec!["DRAFT_RESPONSE".to_owned()],
            allowed_tools: vec![],
            allowed_channels: vec!["email".to_owned()],
            starts_at: String::new(),
            expires_at: String::new(),
            grant_reason: format!("operator grant for {}", session.session_id),
        })
        .await?
        .into_inner()
        .scope
        .expect("scope");
    let revoked = autonomy
        .revoke_delegation_scope(zen_agent_proto::control::RevokeDelegationScopeRequest {
            delegation_scope_id: scope.delegation_scope_id.clone(),
            reason: "operator revoked".to_owned(),
        })
        .await?
        .into_inner()
        .scope
        .expect("revoked");
    assert_eq!(revoked.state, "REVOKED");
    let audit = autonomy
        .list_autonomy_audit_events(zen_agent_proto::control::ListAutonomyAuditEventsRequest {
            workspace_id: "default".to_owned(),
            limit: 20,
        })
        .await?
        .into_inner();
    assert!(!audit.events.is_empty());

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_autonomy_audit_reports_explicit_workspace() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut autonomy =
        zen_agent_proto::control::autonomy_control_client::AutonomyControlClient::connect(
            endpoint.clone(),
        )
        .await?;

    autonomy
        .set_autonomy_level(zen_agent_proto::control::SetAutonomyLevelRequest {
            workspace_id: "workspace-a".to_owned(),
            level: "ASK_BEFORE_ACTION".to_owned(),
        })
        .await?;
    let audit = autonomy
        .list_autonomy_audit_events(zen_agent_proto::control::ListAutonomyAuditEventsRequest {
            workspace_id: "workspace-a".to_owned(),
            limit: 20,
        })
        .await?
        .into_inner();

    assert!(audit.events.iter().any(|event| {
        event.workspace_id == "workspace-a" && event.evidence.contains("workspace=workspace-a")
    }));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_channel_message_trigger_reports_fired_reason() -> Result<()> {
    let (endpoint, config, shutdown_tx, server_task) = spawn_test_server_with_config().await?;
    let service = RuntimeTestBuilder::sqlite()
        .with_database_url(fixture_database_url(&config.database_url).await?)
        .with_workspace_root(config.workspace_root.clone())
        .build_app()
        .await?;
    service.channel().ensure_builtin_channel_seeds().await?;
    service
        .channel()
        .enable_channel_by_adapter_id("email.default")
        .await?;

    let session = service.session().start_session().await?;
    let goal = service
        .stewardship()
        .create_stewardship_goal(zen_agent_app::CreateStewardshipGoalRequest {
            title: "Customer reply".to_owned(),
            success_criteria: "becomes ready on reply".to_owned(),
            stewardship_scope: "channel".to_owned(),
        })
        .await?;
    let follow_up = service
        .stewardship()
        .create_follow_up(zen_agent_app::CreateFollowUpRequest {
            goal_id: goal.goal_id.clone(),
            session_id: session.session_id,
            action_summary: "draft response".to_owned(),
        })
        .await?;
    service
        .stewardship()
        .create_watch_trigger(zen_agent_app::CreateWatchTriggerRequest {
            goal_id: goal.goal_id.clone(),
            follow_up_task_id: follow_up.follow_up_task_id.clone(),
            kind: "CHANNEL_MESSAGE".to_owned(),
            due_at: None,
            channel_adapter_id: Some("email.default".to_owned()),
            external_thread_id: Some("subject:grpc-trigger".to_owned()),
            task_id: None,
        })
        .await?;
    service
        .channel()
        .approve_channel_binding(ChannelBindingReviewRequest {
            adapter_id: "email.default".to_owned(),
            external_user_id: "grpc-trigger@example.com".to_owned(),
            external_thread_id: "subject:grpc-trigger".to_owned(),
            workspace_id: "default".to_owned(),
            session_id: None,
            reason: "approved by grpc trigger smoke".to_owned(),
            operator_id: "operator:test".to_owned(),
        })
        .await?;
    service
        .channel()
        .submit_channel_ingress(ChannelIngressRequest {
            adapter_id: "email.default".to_owned(),
            external_message_id: "grpc-trigger-mail-1".to_owned(),
            external_thread_id: "subject:grpc-trigger".to_owned(),
            external_user_id: "grpc-trigger@example.com".to_owned(),
            text: "reply".to_owned(),
            attachments_json: "[]".to_owned(),
            cursor: None,
            received_at: None,
            skill_names: vec![],
        })
        .await?;

    let mut stewardship =
        zen_agent_proto::control::stewardship_control_client::StewardshipControlClient::connect(
            endpoint.clone(),
        )
        .await?;
    let triggers = stewardship
        .list_watch_triggers(zen_agent_proto::control::ListWatchTriggersRequest {
            goal_id: goal.goal_id,
            limit: 10,
        })
        .await?
        .into_inner();
    assert!(triggers.triggers.iter().any(|trigger| {
        trigger.kind == "CHANNEL_MESSAGE"
            && trigger.state == "FIRED"
            && trigger.fire_reason.contains("grpc-trigger-mail-1")
    }));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_task_outcome_trigger_reports_fired_reason() -> Result<()> {
    let (endpoint, config, shutdown_tx, server_task) =
        spawn_test_server_without_background_scheduler_with_config().await?;
    let service = RuntimeTestBuilder::sqlite()
        .with_database_url(fixture_database_url(&config.database_url).await?)
        .with_workspace_root(config.workspace_root.clone())
        .build_app()
        .await?;

    let session = service.session().start_session().await?;
    let waiting = service
        .session()
        .submit_prompt(
            session.session_id.clone(),
            "tool:native.fs.write {\"path\":\"grpc-task-trigger.txt\",\"content\":\"ok\"}"
                .to_owned(),
        )
        .await?;
    let goal = service
        .stewardship()
        .create_stewardship_goal(zen_agent_app::CreateStewardshipGoalRequest {
            title: "Task outcome".to_owned(),
            success_criteria: "follow-up is ready".to_owned(),
            stewardship_scope: "task".to_owned(),
        })
        .await?;
    service
        .stewardship()
        .create_follow_up(zen_agent_app::CreateFollowUpRequest {
            goal_id: goal.goal_id.clone(),
            session_id: session.session_id,
            action_summary: "inspect outcome".to_owned(),
        })
        .await?;
    service
        .stewardship()
        .create_watch_trigger(zen_agent_app::CreateWatchTriggerRequest {
            goal_id: goal.goal_id.clone(),
            follow_up_task_id: service
                .stewardship()
                .list_follow_ups_for_goal(&goal.goal_id, 10)
                .await?[0]
                .follow_up_task_id
                .clone(),
            kind: "TASK_OUTCOME".to_owned(),
            due_at: None,
            channel_adapter_id: None,
            external_thread_id: None,
            task_id: Some(waiting.task_id.clone()),
        })
        .await?;
    service
        .task()
        .respond_approval(
            waiting.approval_request_id.expect("approval id"),
            "approve".to_owned(),
            "complete task".to_owned(),
        )
        .await?;

    let mut stewardship =
        zen_agent_proto::control::stewardship_control_client::StewardshipControlClient::connect(
            endpoint.clone(),
        )
        .await?;
    let triggers = stewardship
        .list_watch_triggers(zen_agent_proto::control::ListWatchTriggersRequest {
            goal_id: goal.goal_id,
            limit: 10,
        })
        .await?
        .into_inner();
    assert!(triggers.triggers.iter().any(|trigger| {
        trigger.kind == "TASK_OUTCOME"
            && trigger.state == "FIRED"
            && trigger.fire_reason.contains(&waiting.task_id)
    }));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_version_reports_workspace_version() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut client = RuntimeControlClient::connect(endpoint.clone()).await?;
    let reply = client.get_version(GetVersionRequest {}).await?.into_inner();
    assert_eq!(reply.phase, "p5-m5");
    assert_eq!(reply.protocol_version, "zenagent.control.v1");
    assert_eq!(reply.crate_version, env!("CARGO_PKG_VERSION"));
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_session_shell_reports_runtime_state_capability() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut client = SessionControlClient::connect(endpoint.clone()).await?;
    let reply = client
        .get_session_shell(GetSessionShellRequest {})
        .await?
        .into_inner();
    assert_eq!(reply.phase, "p5-m5");
    assert!(reply.session_store_ready);
    assert_eq!(
        reply.supported_rpcs,
        vec![
            "GetSessionShell".to_owned(),
            "ListExtensions".to_owned(),
            "ListSkillPackages".to_owned(),
            "InspectSkillPackage".to_owned(),
            "ViewSkillPackageFile".to_owned(),
            "SetSkillPackageState".to_owned(),
            "ExplainSkillPackage".to_owned(),
            "SubmitGatewayPrompt".to_owned(),
            "ListChannels".to_owned(),
            "SetChannelEnabled".to_owned(),
            "TestChannel".to_owned(),
            "SubmitChannelIngress".to_owned(),
            "ListChannelBindings".to_owned(),
            "ApproveChannelBinding".to_owned(),
            "RejectChannelBinding".to_owned(),
            "ResetChannelBinding".to_owned(),
            "RebindChannelThread".to_owned(),
            "ListChannelBindingDecisions".to_owned(),
            "ListChannelIngressDiagnostics".to_owned(),
            "ListChannelThreadBindings".to_owned(),
            "ListChannelDeliveryAttempts".to_owned(),
            "TickChannelDelivery".to_owned(),
            "ListCompatibility".to_owned(),
            "CreateStewardshipGoal".to_owned(),
            "ListStewardshipGoals".to_owned(),
            "GetStewardshipGoal".to_owned(),
            "CloseStewardshipGoal".to_owned(),
            "CreateFollowUp".to_owned(),
            "ListFollowUps".to_owned(),
            "GetFollowUp".to_owned(),
            "CancelFollowUp".to_owned(),
            "ExplainFollowUp".to_owned(),
            "CreateWatchTrigger".to_owned(),
            "ListWatchTriggers".to_owned(),
            "CreateScheduleIntent".to_owned(),
            "ListScheduleIntents".to_owned(),
            "GetScheduleIntent".to_owned(),
            "PreviewSchedule".to_owned(),
            "ApproveScheduleIntent".to_owned(),
            "CancelScheduleIntent".to_owned(),
            "RejectScheduleIntent".to_owned(),
            "ActivateScheduleIntent".to_owned(),
            "PauseRecurringTrigger".to_owned(),
            "ResumeRecurringTrigger".to_owned(),
            "CancelRecurringTrigger".to_owned(),
            "ListUpcomingSchedules".to_owned(),
            "EvaluateFollowUpTriggers".to_owned(),
            "ExecuteScheduledAutomationRuns".to_owned(),
            "ListScheduledAutomationRuns".to_owned(),
            "ManualResumeFollowUp".to_owned(),
            "ListGoalMemoryLinks".to_owned(),
            "SetAutonomyLevel".to_owned(),
            "GetAutonomyLevel".to_owned(),
            "GrantDelegationScope".to_owned(),
            "ListDelegationScopes".to_owned(),
            "RevokeDelegationScope".to_owned(),
            "DecideAutonomy".to_owned(),
            "ListAutonomyAuditEvents".to_owned(),
            "GetProviderStatus".to_owned(),
            "ListModels".to_owned(),
            "SwitchModel".to_owned(),
            "StartSession".to_owned(),
            "ValidateSessionResourcePath".to_owned(),
            "GetSession".to_owned(),
            "SubmitPrompt".to_owned(),
            "GetSessionTranscript".to_owned(),
            "WatchSessionEvents".to_owned(),
            "InterruptSession".to_owned(),
            "CancelTurn".to_owned(),
            "ResumeSession".to_owned(),
            "RespondApproval".to_owned(),
            "ListRememberedApprovals".to_owned(),
            "RevokeRememberedApproval".to_owned(),
            "ListProfileFacts".to_owned(),
            "GetProfileFact".to_owned(),
            "ExplainProfileFact".to_owned(),
            "DisableProfileFact".to_owned(),
            "ResetProfileFacts".to_owned(),
            "ListSkillCandidates".to_owned(),
            "GetSkillCandidate".to_owned(),
            "ReviewSkillCandidate".to_owned(),
            "ImportSkillCandidate".to_owned(),
            "ImportSkillPackage".to_owned(),
            "ExportSkillPackage".to_owned(),
            "ListSkillRegistryEntries".to_owned(),
            "ActivateSkillVersion".to_owned(),
            "DisableSkillRegistryEntry".to_owned(),
            "RetireSkillRegistryEntry".to_owned(),
            "RollbackSkillRegistryEntry".to_owned(),
            "ListTasks".to_owned(),
            "GetTask".to_owned(),
            "CancelTask".to_owned(),
            "ListTaskGraphs".to_owned(),
            "GetTaskGraph".to_owned(),
            "CreateDelegatedTaskPlan".to_owned(),
            "ReviewDelegatedTaskPlan".to_owned(),
            "CancelChildTask".to_owned(),
            "CancelTaskGraph".to_owned(),
            "ResumeParentFromTaskGraph".to_owned(),
            "WatchTaskEvents".to_owned(),
            "ListKnowledgeBackends".to_owned(),
            "InspectKnowledgeBackend".to_owned(),
            "CheckKnowledgeBackend".to_owned(),
            "SearchKnowledge".to_owned(),
            "GetSessionDiagnostics".to_owned(),
            "GetTaskDiagnostics".to_owned(),
        ]
    );
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_stewardship_exposes_scheduled_automation_run_rpcs() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut stewardship =
        zen_agent_proto::control::stewardship_control_client::StewardshipControlClient::connect(
            endpoint.clone(),
        )
        .await?;
    let goal = stewardship
        .create_stewardship_goal(zen_agent_proto::control::CreateStewardshipGoalRequest {
            title: "Scheduled automation RPC".to_owned(),
            success_criteria: "RPCs expose run state".to_owned(),
            stewardship_scope: "scheduled automation".to_owned(),
        })
        .await?
        .into_inner()
        .goal
        .expect("goal");

    let listed = stewardship
        .list_scheduled_automation_runs(
            zen_agent_proto::control::ListScheduledAutomationRunsRequest {
                goal_id: goal.goal_id,
                limit: 10,
            },
        )
        .await?
        .into_inner();
    let tick = stewardship
        .execute_scheduled_automation_runs(
            zen_agent_proto::control::ExecuteScheduledAutomationRunsRequest {
                workspace_id: "default".to_owned(),
                limit: 10,
            },
        )
        .await?
        .into_inner();

    assert!(listed.runs.is_empty());
    assert_eq!(tick.inspected_count, 0);
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_profile_control_lists_explains_disables_and_resets_profile_facts() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut session_client = SessionControlClient::connect(endpoint.clone()).await?;
    let mut profile_client = ProfileControlClient::connect(endpoint.clone()).await?;

    let started = session_client
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();

    for prompt_text in [
        "please keep the implementation plan concise",
        "give me another concise plan for this task",
    ] {
        session_client
            .submit_prompt(SubmitPromptRequest {
                subagent_preset: None,
                interaction_capabilities: Vec::new(),
                session_id: started.session_id.clone(),
                prompt_text: prompt_text.to_owned(),
                skill_names: vec![],
                turn_id: String::new(),
            })
            .await?;
    }

    let listed = profile_client
        .list_profile_facts(ListProfileFactsRequest {
            state: "ACTIVE".to_owned(),
            limit: 16,
        })
        .await?
        .into_inner();
    let fact = listed
        .facts
        .iter()
        .find(|fact| fact.profile_key == "preference.output.concise_plans")
        .cloned()
        .expect("active concise plan preference");

    assert_eq!(fact.state, "ACTIVE");
    assert!(fact.stable_evidence_count >= 2);

    let fetched = profile_client
        .get_profile_fact(GetProfileFactRequest {
            profile_fact_id: fact.profile_fact_id.clone(),
        })
        .await?
        .into_inner()
        .fact
        .expect("profile fact");
    assert_eq!(fetched.profile_key, "preference.output.concise_plans");

    let explained = profile_client
        .explain_profile_fact(ExplainProfileFactRequest {
            profile_fact_id: fact.profile_fact_id.clone(),
        })
        .await?
        .into_inner();
    assert!(explained.explanation.contains("concise"));
    assert!(explained.source_experience_ids.len() >= 2);

    let disabled = profile_client
        .disable_profile_fact(DisableProfileFactRequest {
            profile_fact_id: fact.profile_fact_id.clone(),
            reason: "operator override".to_owned(),
        })
        .await?
        .into_inner()
        .fact
        .expect("disabled profile fact");
    assert_eq!(disabled.state, "DISABLED");
    assert_eq!(disabled.disabled_reason, "operator override");

    let disabled_list = profile_client
        .list_profile_facts(ListProfileFactsRequest {
            state: "DISABLED".to_owned(),
            limit: 16,
        })
        .await?
        .into_inner();
    assert!(disabled_list
        .facts
        .iter()
        .any(|entry| entry.profile_fact_id == fact.profile_fact_id));

    let reset = profile_client
        .reset_profile_facts(ResetProfileFactsRequest {})
        .await?
        .into_inner();
    assert!(reset.reset_count >= 1);

    let empty = profile_client
        .list_profile_facts(ListProfileFactsRequest {
            state: "ACTIVE".to_owned(),
            limit: 16,
        })
        .await?
        .into_inner();
    assert!(empty.facts.is_empty());

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_memory_evidence_control_lists_session_scoped_chunks() -> Result<()> {
    let (endpoint, config, shutdown_tx, server_task) = spawn_test_server_with_config().await?;
    let service = RuntimeTestBuilder::sqlite()
        .with_database_url(fixture_database_url(&config.database_url).await?)
        .with_workspace_root(config.workspace_root.clone())
        .build_app()
        .await?;
    let started = service.session().start_session().await?;
    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "use a tool to echo hello".to_owned(),
        )
        .await?;

    let mut client = MemoryEvidenceControlClient::connect(endpoint.clone()).await?;
    let reply = client
        .list_memory_evidence(ListMemoryEvidenceRequest {
            workspace_id: started.workspace_id.clone(),
            goal_id: String::new(),
            session_id: started.session_id.clone(),
            scope: "SESSION".to_owned(),
            limit: 10,
        })
        .await?
        .into_inner();
    let chunk = reply
        .chunks
        .iter()
        .find(|chunk| {
            chunk
                .provenance
                .as_ref()
                .map(|item| item.source_kind.as_str())
                == Some("TOOL_OUTPUT_PROJECTION")
        })
        .expect("tool output projection chunk");

    assert!(chunk.chunk_id.starts_with("mev:"));
    assert_eq!(chunk.lifecycle_state, "ADMITTED");
    assert_eq!(chunk.review_state, "ACCEPTED");
    assert!(chunk
        .provenance
        .as_ref()
        .expect("provenance")
        .source_identity
        .starts_with("tool-output:"));
    assert_eq!(
        chunk
            .provenance
            .as_ref()
            .expect("provenance")
            .source_session_id,
        started.session_id
    );
    assert!(chunk.normalized_content.contains("hello"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn memory_recall_and_deposition_diagnostics_round_trip() -> Result<()> {
    let (endpoint, config, shutdown_tx, server_task) = spawn_test_server_with_config().await?;
    let policy = MemoryDepositionPolicy {
        enabled: true,
        archivist_mode: MemoryArchivistMode::Deterministic,
        archivist_trigger: MemoryArchivistTrigger::ExplicitOnly,
        auto_accept_kinds: vec![MemoryDepositionKind::Decision],
        ..MemoryDepositionPolicy::default()
    };
    let service = RuntimeTestBuilder::sqlite()
        .with_database_url(fixture_database_url(&config.database_url).await?)
        .with_workspace_root(config.workspace_root.clone())
        .with_memory_deposition_policy(policy)
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;
    service
        .memory()
        .run_memory_archivist_with_source_for_test(
            started.workspace_id.clone(),
            "Decision: use concise plans secret=raw-grpc-secret".to_owned(),
        )
        .await?;
    let waiting = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            r#"tool:memory.recall_on_demand {"query_text":"concise plans","scopes":["WORKSPACE"],"limit":5,"min_score":1,"char_budget":2048}"#
                .to_owned(),
        )
        .await?;
    service
        .task()
        .respond_approval(
            waiting.approval_request_id.expect("approval id"),
            "approve".to_owned(),
            "gRPC diagnostics".to_owned(),
        )
        .await?;

    let mut memory_client = MemoryEvidenceControlClient::connect(endpoint.clone()).await?;
    let recall = memory_client
        .recall_memory_on_demand(RecallMemoryOnDemandRequest {
            workspace_id: started.workspace_id.clone(),
            session_id: Some(started.session_id.clone()),
            query_text: "concise plans".to_owned(),
            scopes: vec!["WORKSPACE".to_owned()],
            limit: 5,
            min_score: Some(1),
            char_budget: Some(2048),
        })
        .await?
        .into_inner();
    assert_eq!(recall.state, "ok");
    assert_eq!(recall.reason, "matched");
    assert_eq!(recall.citations.len(), 1);
    assert_eq!(recall.adapter_path, "fts");
    assert!(recall.candidate_count >= recall.selected_count);
    assert_eq!(recall.selected_count, 1);
    assert!(recall
        .top_result_breakdown
        .as_deref()
        .is_some_and(|value| value.contains("title_exact=") && value.contains("path=fts")));
    let recall_debug = format!("{recall:?}");
    assert!(!recall_debug.contains("Decision: use concise plans"));
    assert!(!recall_debug.contains("raw-grpc-secret"));

    let mut diagnostics_client = DiagnosticsControlClient::connect(endpoint).await?;
    let diagnostics = diagnostics_client
        .get_session_diagnostics(GetSessionDiagnosticsRequest {
            session_id: started.session_id,
            after_sequence_no: 0,
            limit: 100,
        })
        .await?
        .into_inner();
    let deposition = diagnostics
        .memory_deposition
        .expect("deposition diagnostics");
    assert_eq!(deposition.accepted_count, 1);
    assert_eq!(
        deposition.accepted_write_sanitization_posture,
        "sanitized_metadata_only"
    );
    assert_eq!(deposition.archivist_preset, "explicit_only");
    assert!(!deposition.threshold_opt_in_effective);
    assert_eq!(deposition.threshold_turn_count, 20);
    assert_eq!(deposition.threshold_tool_call_count, 12);
    assert_eq!(deposition.threshold_context_pressure_basis_points, 7_500);
    assert!(deposition.latest_threshold_outcome.is_none());
    let hygiene = deposition
        .hygiene
        .as_ref()
        .expect("deposition hygiene diagnostics");
    assert_eq!(hygiene.run_retention_limit, 100);
    assert_eq!(hygiene.candidate_retention_limit, 100);
    assert_eq!(hygiene.observed_run_count, 1);
    assert_eq!(hygiene.accepted_count, 1);
    assert_eq!(hygiene.accepted_sanitized_count, 1);
    assert!(hygiene.misconfiguration_hints.is_empty());
    let recall_tool = diagnostics.memory_recall_tool.expect("recall diagnostics");
    assert_eq!(recall_tool.state, "ok");
    assert_eq!(recall_tool.reason, "matched");
    assert_eq!(recall_tool.citation_count, 1);
    assert_eq!(recall_tool.adapter_path, "model_projection");
    assert_eq!(recall_tool.selected_count, 1);
    assert!(recall_tool.top_result_breakdown.is_none());

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn archivist_threshold_and_hygiene_round_trip_is_metadata_only() -> Result<()> {
    let policy = MemoryDepositionPolicy {
        enabled: true,
        preset: MemoryArchivistPreset::Threshold,
        archivist_mode: MemoryArchivistMode::Deterministic,
        archivist_trigger: MemoryArchivistTrigger::Threshold,
        thresholds: MemoryArchivistThresholds {
            enabled: true,
            turn_count: 3,
            tool_call_count: 2,
            context_pressure_basis_points: 6_000,
            ..MemoryArchivistThresholds::default()
        },
        ..MemoryDepositionPolicy::default()
    };
    let (endpoint, shutdown_tx, server_task) =
        spawn_test_server_with_memory_deposition_policy(policy).await?;
    let session_id = start_session(endpoint.clone()).await?;

    let mut diagnostics_client = DiagnosticsControlClient::connect(endpoint).await?;
    let diagnostics = diagnostics_client
        .get_session_diagnostics(GetSessionDiagnosticsRequest {
            session_id,
            after_sequence_no: 0,
            limit: 100,
        })
        .await?
        .into_inner();
    let deposition = diagnostics
        .memory_deposition
        .expect("deposition diagnostics");
    assert_eq!(deposition.archivist_preset, "threshold");
    assert!(deposition.threshold_opt_in_effective);
    assert_eq!(deposition.threshold_turn_count, 3);
    assert_eq!(deposition.threshold_tool_call_count, 2);
    assert_eq!(deposition.threshold_context_pressure_basis_points, 6_000);
    assert!(deposition.latest_threshold_outcome.is_none());
    let hygiene = deposition
        .hygiene
        .as_ref()
        .expect("deposition hygiene diagnostics");
    assert_eq!(hygiene.observed_run_count, 0);
    assert_eq!(hygiene.observed_candidate_count, 0);
    assert_eq!(hygiene.duplicate_count, 0);
    assert!(hygiene.latest_duplicate_reason.is_none());
    assert!(hygiene.misconfiguration_hints.is_empty());
    assert!(hygiene.degraded_reason.is_none());
    assert!(!format!("{deposition:?}").contains("memory archivist threshold extraction"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_memory_quality_round_trip_is_metadata_only() -> Result<()> {
    let (endpoint, config, shutdown_tx, server_task) = spawn_test_server_with_config().await?;
    let policy = MemoryDepositionPolicy {
        enabled: true,
        archivist_mode: MemoryArchivistMode::Deterministic,
        archivist_trigger: MemoryArchivistTrigger::ExplicitOnly,
        auto_accept_kinds: vec![MemoryDepositionKind::Decision],
        ..MemoryDepositionPolicy::default()
    };
    let service = RuntimeTestBuilder::sqlite()
        .with_database_url(fixture_database_url(&config.database_url).await?)
        .with_workspace_root(config.workspace_root.clone())
        .with_memory_deposition_policy(policy)
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;
    service
        .memory()
        .run_memory_archivist_with_source_for_test(
            started.workspace_id.clone(),
            "Decision: keep grpc quality raw secret".to_owned(),
        )
        .await?;
    service
        .memory()
        .remember_workspace_memory(
            started.workspace_id.clone(),
            "grpc quality".to_owned(),
            "grpc quality raw memory secret".to_owned(),
        )
        .await?;

    let mut memory_client = MemoryEvidenceControlClient::connect(endpoint.clone()).await?;
    let reply = memory_client
        .get_memory_quality(GetMemoryQualityRequest {
            workspace_id: started.workspace_id.clone(),
        })
        .await?
        .into_inner();
    let snapshot = reply.snapshot.expect("memory quality snapshot");

    assert_eq!(snapshot.workspace_id, started.workspace_id);
    assert!(snapshot.active_memory_count >= 1);
    assert_eq!(snapshot.deposition_accepted_count, 1);
    assert!(
        snapshot
            .skipped_deposition_rate
            .as_ref()
            .expect("skipped deposition rate")
            .denominator
            >= 1
    );
    assert_eq!(snapshot.vector_candidate_readiness, "insufficient");
    assert!(!snapshot.advisory_notes.is_empty());
    let debug = format!("{snapshot:?}");
    assert!(!debug.contains("raw secret"));
    assert!(!debug.contains("raw memory secret"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn memory_importance_and_tool_rule_diagnostics_round_trip() -> Result<()> {
    let (endpoint, config, shutdown_tx, server_task) = spawn_test_server_with_config().await?;
    let policy = MemoryDepositionPolicy {
        enabled: true,
        ..MemoryDepositionPolicy::default()
    };
    let service = RuntimeTestBuilder::sqlite()
        .with_database_url(fixture_database_url(&config.database_url).await?)
        .with_workspace_root(config.workspace_root.clone())
        .with_memory_deposition_policy(policy)
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;
    let important = service
        .memory()
        .remember_workspace_memory(
            started.workspace_id.clone(),
            "alpha-important".to_owned(),
            "alpha important recall target".to_owned(),
        )
        .await?;
    service
        .memory()
        .propose_memory_deposition_candidate_for_test(accepted_candidate(
            &started.workspace_id,
            &important.memory_id,
            MemoryDepositionKind::Decision,
            MemoryImportanceSignal::ExplicitUserEdict,
        ))
        .await?;
    let rule = service
        .memory()
        .remember_workspace_memory(
            started.workspace_id.clone(),
            "tool-rule".to_owned(),
            "tool-rule-grpc-secret should only appear in prompt, not diagnostics".to_owned(),
        )
        .await?;
    service
        .memory()
        .propose_memory_deposition_candidate_for_test(accepted_candidate(
            &started.workspace_id,
            &rule.memory_id,
            MemoryDepositionKind::ToolRule,
            MemoryImportanceSignal::RepeatedToolFailure,
        ))
        .await?;
    service
        .session()
        .submit_prompt(started.session_id.clone(), "alpha important".to_owned())
        .await?;

    let mut memory_client = MemoryEvidenceControlClient::connect(endpoint.clone()).await?;
    let recall = memory_client
        .recall_memory_on_demand(RecallMemoryOnDemandRequest {
            workspace_id: started.workspace_id.clone(),
            session_id: Some(started.session_id.clone()),
            query_text: "alpha important".to_owned(),
            scopes: vec!["WORKSPACE".to_owned()],
            limit: 5,
            min_score: Some(1),
            char_budget: Some(2048),
        })
        .await?
        .into_inner();
    assert!(recall
        .top_result_breakdown
        .as_deref()
        .is_some_and(|value| value.contains("importance_boost=8")));

    let diagnostics = DiagnosticsControlClient::connect(endpoint)
        .await?
        .get_session_diagnostics(GetSessionDiagnosticsRequest {
            session_id: started.session_id,
            after_sequence_no: 0,
            limit: 100,
        })
        .await?
        .into_inner();
    assert_eq!(diagnostics.tool_rule_projection_state, "ok");
    assert_eq!(diagnostics.tool_rule_projection_count, 1);
    assert!(diagnostics.tool_rule_projection_rendered_chars > 0);
    assert!(!diagnostics.tool_rule_projection_truncated);
    assert_eq!(diagnostics.tool_rule_projection_note, "used_tool_rules");
    assert!(diagnostics
        .memory_recall_top_result_breakdown
        .contains("importance_boost=8"));
    let debug = format!("{diagnostics:?}");
    assert!(!debug.contains("tool-rule-grpc-secret"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn memory_importance_review_round_trip_is_metadata_only() -> Result<()> {
    let (endpoint, config, shutdown_tx, server_task) = spawn_test_server_with_config().await?;
    let policy = MemoryDepositionPolicy {
        enabled: true,
        ..MemoryDepositionPolicy::default()
    };
    let service = RuntimeTestBuilder::sqlite()
        .with_database_url(fixture_database_url(&config.database_url).await?)
        .with_workspace_root(config.workspace_root.clone())
        .with_memory_deposition_policy(policy)
        .build_memory_aware()
        .await?;
    let started = service.session().start_session().await?;
    let memory = service
        .memory()
        .remember_workspace_memory(
            started.workspace_id.clone(),
            "grpc importance metadata".to_owned(),
            "raw-grpc-importance-secret must not appear".to_owned(),
        )
        .await?;
    service
        .memory()
        .propose_memory_importance_for_test(
            started.workspace_id.clone(),
            memory.memory_id.clone(),
            MemoryImportanceTag::High,
            MemoryImportanceSignal::ExplicitUserEdict,
        )
        .await?;

    let mut memory_client = MemoryEvidenceControlClient::connect(endpoint.clone()).await?;
    let pending = memory_client
        .list_memory_importance(ListMemoryImportanceRequest {
            workspace_id: started.workspace_id.clone(),
            review_state: "proposed".to_owned(),
            limit: 10,
        })
        .await?
        .into_inner();
    assert_eq!(pending.records.len(), 1);
    assert_eq!(pending.records[0].memory_id, memory.memory_id);
    assert_eq!(pending.records[0].tag, "high");
    assert_eq!(pending.records[0].review_state, "proposed");

    let committed = memory_client
        .commit_memory_importance(CommitMemoryImportanceRequest {
            workspace_id: started.workspace_id.clone(),
            memory_id: memory.memory_id.clone(),
            operator_note: "accepted over grpc".to_owned(),
        })
        .await?
        .into_inner()
        .record
        .expect("committed record");
    assert_eq!(committed.memory_id, memory.memory_id);
    assert_eq!(committed.review_state, "committed");
    assert_eq!(committed.operator_note, "accepted over grpc");

    let committed_list = memory_client
        .list_memory_importance(ListMemoryImportanceRequest {
            workspace_id: started.workspace_id,
            review_state: "committed".to_owned(),
            limit: 10,
        })
        .await?
        .into_inner();
    assert_eq!(committed_list.records.len(), 1);
    assert_eq!(committed_list.records[0].review_state, "committed");

    let overridden = memory_client
        .override_memory_importance(OverrideMemoryImportanceRequest {
            workspace_id: committed.workspace_id.clone(),
            memory_id: committed.memory_id.clone(),
            tag: "low".to_owned(),
            operator_note: "lowered over grpc".to_owned(),
        })
        .await?
        .into_inner()
        .record
        .expect("overridden record");
    assert_eq!(overridden.tag, "low");
    assert_eq!(overridden.review_state, "overridden");

    let debug = format!("{pending:?} {committed:?} {committed_list:?} {overridden:?}");
    assert!(!debug.contains("raw-grpc-importance-secret"));
    assert!(!debug.contains("grpc importance metadata"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_skill_candidate_control_lists_inspects_and_reviews_candidates() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut session_client = SessionControlClient::connect(endpoint.clone()).await?;
    let mut candidate_client = SkillControlClient::connect(endpoint.clone()).await?;

    let started = session_client
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();

    for prompt_text in [
        "Create a concise implementation plan for cargo test validation",
        "Create a concise implementation plan for workspace validation",
    ] {
        session_client
            .submit_prompt(SubmitPromptRequest {
                subagent_preset: None,
                interaction_capabilities: Vec::new(),
                session_id: started.session_id.clone(),
                prompt_text: prompt_text.to_owned(),
                skill_names: vec![],
                turn_id: String::new(),
            })
            .await?;
    }

    let listed = candidate_client
        .list_skill_candidates(ListSkillCandidatesRequest {
            state: "NEEDS_REVIEW".to_owned(),
            limit: 20,
        })
        .await?
        .into_inner();
    assert_eq!(listed.candidates.len(), 1);
    let candidate_id = listed.candidates[0].skill_candidate_id.clone();

    let reviewed = candidate_client
        .review_skill_candidate(ReviewSkillCandidateRequest {
            skill_candidate_id: candidate_id,
            decision: "ACCEPTED".to_owned(),
            operator_note: "Accepted as candidate only; M4 activates lifecycle.".to_owned(),
        })
        .await?
        .into_inner()
        .candidate
        .expect("reviewed candidate");
    assert_eq!(reviewed.state, "ACCEPTED");

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_skill_lifecycle_imports_activates_and_rolls_back_versions() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut session_client = SessionControlClient::connect(endpoint.clone()).await?;
    let mut skill_client = SkillControlClient::connect(endpoint.clone()).await?;

    let started = session_client
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    for prompt_text in [
        "Create a concise implementation plan for cargo test validation",
        "Create a concise implementation plan for workspace validation",
    ] {
        session_client
            .submit_prompt(SubmitPromptRequest {
                subagent_preset: None,
                interaction_capabilities: Vec::new(),
                session_id: started.session_id.clone(),
                prompt_text: prompt_text.to_owned(),
                skill_names: vec![],
                turn_id: String::new(),
            })
            .await?;
    }

    let candidate = skill_client
        .list_skill_candidates(ListSkillCandidatesRequest {
            state: "NEEDS_REVIEW".to_owned(),
            limit: 20,
        })
        .await?
        .into_inner()
        .candidates
        .remove(0);
    let accepted = skill_client
        .review_skill_candidate(ReviewSkillCandidateRequest {
            skill_candidate_id: candidate.skill_candidate_id,
            decision: "ACCEPTED".to_owned(),
            operator_note: "accepted".to_owned(),
        })
        .await?
        .into_inner()
        .candidate
        .expect("accepted");

    let imported = skill_client
        .import_skill_candidate(ImportSkillCandidateRequest {
            skill_candidate_id: accepted.skill_candidate_id,
            operator_note: "import".to_owned(),
        })
        .await?
        .into_inner()
        .entry
        .expect("entry");
    assert_eq!(imported.versions[0].rollout_state, "INACTIVE");

    let activated = skill_client
        .activate_skill_version(ActivateSkillVersionRequest {
            skill_registry_entry_id: imported.skill_registry_entry_id.clone(),
            skill_version_id: imported.versions[0].skill_version_id.clone(),
        })
        .await?
        .into_inner()
        .entry
        .expect("entry");
    assert_eq!(
        activated.active_version_id,
        activated.versions[0].skill_version_id
    );

    let listed = skill_client
        .list_skill_registry_entries(ListSkillRegistryEntriesRequest {
            state: "ACTIVE".to_owned(),
            limit: 20,
        })
        .await?
        .into_inner();
    assert_eq!(listed.entries.len(), 1);

    let rolled_back = skill_client
        .rollback_skill_registry_entry(RollbackSkillRegistryEntryRequest {
            skill_registry_entry_id: imported.skill_registry_entry_id,
            target_skill_version_id: imported.versions[0].skill_version_id.clone(),
        })
        .await?
        .into_inner()
        .entry
        .expect("rolled back entry");
    assert_eq!(rolled_back.versions.len(), 1);

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_skill_lifecycle_imports_and_exports_filesystem_package() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    seed_default_skill_descriptors(&layout)?;
    let package_dir = layout.profile_dir.join("skills").join("planner");
    std::fs::create_dir_all(&package_dir)?;
    std::fs::write(
        package_dir.join("SKILL.md"),
        r#"---
name: skill.planner
description: Planning package.
version: 1.0.0
category: planning
---
Prefer concise implementation plans.
"#,
    )?;
    let (endpoint, shutdown_tx, server_task) = spawn_profile_service(&layout.profile_dir).await?;
    let mut lifecycle_client = SkillControlClient::connect(endpoint.clone()).await?;

    let imported = lifecycle_client
        .import_skill_package(ImportSkillPackageRequest {
            skill_name: "skill.planner".to_owned(),
            operator_note: "import package".to_owned(),
        })
        .await?
        .into_inner()
        .entry
        .expect("imported entry");
    assert!(imported.active_version_id.is_empty());
    assert_eq!(imported.versions[0].rollout_state, "INACTIVE");
    assert_eq!(
        imported.versions[0].filesystem_provenance_kind,
        "IMPORTED_PACKAGE"
    );
    assert_eq!(
        imported.versions[0].filesystem_package_name,
        "skill.planner"
    );

    let missing_active = lifecycle_client
        .export_skill_package(ExportSkillPackageRequest {
            skill_registry_entry_id: imported.skill_registry_entry_id.clone(),
            target_package_dir: "exported/planner".to_owned(),
            overwrite: false,
            operator_note: "export inactive".to_owned(),
        })
        .await
        .expect_err("inactive entry cannot export");
    assert_eq!(missing_active.code(), tonic::Code::FailedPrecondition);

    let activated = lifecycle_client
        .activate_skill_version(ActivateSkillVersionRequest {
            skill_registry_entry_id: imported.skill_registry_entry_id.clone(),
            skill_version_id: imported.versions[0].skill_version_id.clone(),
        })
        .await?
        .into_inner()
        .entry
        .expect("activated entry");
    let exported = lifecycle_client
        .export_skill_package(ExportSkillPackageRequest {
            skill_registry_entry_id: activated.skill_registry_entry_id.clone(),
            target_package_dir: "exported/planner".to_owned(),
            overwrite: false,
            operator_note: "export package".to_owned(),
        })
        .await?
        .into_inner()
        .export
        .expect("export snapshot");
    assert_eq!(
        exported.skill_registry_entry_id,
        activated.skill_registry_entry_id
    );
    assert_eq!(exported.skill_version_id, activated.active_version_id);
    assert_eq!(exported.package_dir, "exported/planner");
    assert_eq!(exported.skill_md_relative_path, "exported/planner/SKILL.md");

    let conflict = lifecycle_client
        .export_skill_package(ExportSkillPackageRequest {
            skill_registry_entry_id: activated.skill_registry_entry_id,
            target_package_dir: "exported/planner".to_owned(),
            overwrite: false,
            operator_note: "conflict".to_owned(),
        })
        .await
        .expect_err("conflict should map to AlreadyExists");
    assert_eq!(conflict.code(), tonic::Code::AlreadyExists);

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_start_session_returns_backend_owned_session() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut client = SessionControlClient::connect(endpoint.clone()).await?;
    let started = client
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    let fetched = client
        .get_session(GetSessionRequest {
            session_id: started.session_id.clone(),
        })
        .await?
        .into_inner();

    assert_eq!(fetched.session_id, started.session_id);
    assert_eq!(fetched.runtime_event_count, 1);
    assert_eq!(fetched.last_event_type, "SessionStarted");
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_submit_prompt_returns_completed_task_snapshot() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut client = SessionControlClient::connect(endpoint.clone()).await?;

    let started = client
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    let reply = client
        .submit_prompt(SubmitPromptRequest {
            subagent_preset: None,
            interaction_capabilities: Vec::new(),
            session_id: started.session_id.clone(),
            prompt_text: "hello world".to_owned(),
            skill_names: vec![],
            turn_id: String::new(),
        })
        .await?
        .into_inner();
    let fetched = client
        .get_session(GetSessionRequest {
            session_id: started.session_id.clone(),
        })
        .await?
        .into_inner();

    assert_eq!(reply.assistant_text, "stub-echo: hello world");
    assert!(!reply.task_id.is_empty());
    assert_eq!(reply.task_lifecycle_state, "COMPLETED");
    assert!(reply.runtime_event_count >= 8);
    assert!(fetched.runtime_event_count >= 8);
    assert_eq!(fetched.last_event_type, "TaskStateChanged");
    assert_eq!(fetched.latest_task_id, reply.task_id);
    assert_eq!(fetched.latest_task_lifecycle_state, "COMPLETED");

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn grpc_submit_acp_prompt_explicit_turn_id_acks_before_completion() -> Result<()> {
    use tokio::time::{sleep, timeout, Duration};

    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut client = SessionControlClient::connect(endpoint.clone()).await?;

    let started = client
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    let turn_id = Uuid::new_v4().to_string();
    let reply = timeout(
        Duration::from_secs(3),
        client.submit_acp_prompt(SubmitPromptRequest {
            subagent_preset: None,
            interaction_capabilities: Vec::new(),
            session_id: started.session_id.clone(),
            prompt_text: "hello early grpc".to_owned(),
            skill_names: vec![],
            turn_id: turn_id.clone(),
        }),
    )
    .await
    .map_err(|_| anyhow::anyhow!("SubmitPrompt unary did not early-ack within 3s"))??
    .into_inner();
    assert_eq!(reply.turn_id, turn_id);
    assert_eq!(reply.task_lifecycle_state, "PLANNED");
    assert!(reply.assistant_text.is_empty());

    // Poll session snapshot instead of watch stream so the assertion does not depend on
    // stream scheduling against the AckOnAccept continuation task.
    let mut saw_completed = false;
    for _ in 0..50 {
        let fetched = client
            .get_session(GetSessionRequest {
                session_id: started.session_id.clone(),
            })
            .await?
            .into_inner();
        if fetched.latest_task_lifecycle_state == "COMPLETED"
            && fetched.last_event_type == "TaskStateChanged"
        {
            saw_completed = true;
            break;
        }
        let diagnostics = DiagnosticsControlClient::connect(endpoint.clone())
            .await?
            .get_session_diagnostics(GetSessionDiagnosticsRequest {
                session_id: started.session_id.clone(),
                after_sequence_no: 0,
                limit: 100,
            })
            .await?
            .into_inner();
        if diagnostics
            .runtime_events
            .iter()
            .any(|event| event.event_type == "AssistantTurnCompleted")
        {
            saw_completed = true;
            break;
        }
        sleep(Duration::from_millis(50)).await;
    }
    assert!(
        saw_completed,
        "expected AssistantTurnCompleted after early-ack continuation"
    );

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn grpc_submit_prompt_turn_correlation_validates_echoes_and_conflicts() -> Result<()> {
    use tokio::time::{sleep, Duration};

    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut client = SessionControlClient::connect(endpoint.clone()).await?;
    let started = client
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();

    let legacy = client
        .submit_prompt(SubmitPromptRequest {
            subagent_preset: None,
            interaction_capabilities: Vec::new(),
            session_id: started.session_id.clone(),
            prompt_text: "legacy turn".to_owned(),
            skill_names: Vec::new(),
            turn_id: String::new(),
        })
        .await?
        .into_inner();
    assert_eq!(
        Uuid::parse_str(&legacy.turn_id)?.get_version(),
        Some(uuid::Version::Random)
    );

    let requested = Uuid::new_v4().to_string();
    let explicit = client
        .submit_prompt(SubmitPromptRequest {
            subagent_preset: None,
            interaction_capabilities: Vec::new(),
            session_id: started.session_id.clone(),
            prompt_text: "explicit turn".to_owned(),
            skill_names: Vec::new(),
            turn_id: requested.clone(),
        })
        .await?
        .into_inner();
    assert_eq!(explicit.turn_id, requested);
    assert_eq!(explicit.task_lifecycle_state, "COMPLETED");
    {
        let mut saw_completed = false;
        let mut stable_count = None;
        for _ in 0..50 {
            let fetched = client
                .get_session(GetSessionRequest {
                    session_id: started.session_id.clone(),
                })
                .await?
                .into_inner();
            let diagnostics = DiagnosticsControlClient::connect(endpoint.clone())
                .await?
                .get_session_diagnostics(GetSessionDiagnosticsRequest {
                    session_id: started.session_id.clone(),
                    after_sequence_no: 0,
                    limit: 100,
                })
                .await?
                .into_inner();
            let completed = diagnostics
                .runtime_events
                .iter()
                .any(|event| event.event_type == "AssistantTurnCompleted")
                && fetched.latest_task_lifecycle_state == "COMPLETED";
            if completed {
                if stable_count == Some(fetched.runtime_event_count) {
                    saw_completed = true;
                    break;
                }
                stable_count = Some(fetched.runtime_event_count);
            }
            sleep(Duration::from_millis(50)).await;
        }
        assert!(
            saw_completed,
            "expected stable AssistantTurnCompleted before duplicate"
        );
    }
    let before_rejections = client
        .get_session(GetSessionRequest {
            session_id: started.session_id.clone(),
        })
        .await?
        .into_inner()
        .runtime_event_count;

    let duplicate = client
        .submit_prompt(SubmitPromptRequest {
            subagent_preset: None,
            interaction_capabilities: Vec::new(),
            session_id: started.session_id.clone(),
            prompt_text: "duplicate".to_owned(),
            skill_names: Vec::new(),
            turn_id: requested,
        })
        .await
        .expect_err("duplicate turn must conflict");
    assert_eq!(duplicate.code(), tonic::Code::AlreadyExists);
    let malformed = client
        .submit_prompt(SubmitPromptRequest {
            subagent_preset: None,
            interaction_capabilities: Vec::new(),
            session_id: started.session_id.clone(),
            prompt_text: "malformed".to_owned(),
            skill_names: Vec::new(),
            turn_id: "not-a-uuid".to_owned(),
        })
        .await
        .expect_err("malformed turn must be invalid");
    assert_eq!(malformed.code(), tonic::Code::InvalidArgument);
    let after_rejections = client
        .get_session(GetSessionRequest {
            session_id: started.session_id,
        })
        .await?
        .into_inner()
        .runtime_event_count;
    assert_eq!(after_rejections, before_rejections);

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_approval_expiry_reconciles_on_restart_and_late_approve_conflicts() -> Result<()> {
    let temp_root =
        std::env::temp_dir().join(format!("zen-agent-grpc-approval-expiry-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&temp_root)?;
    let layout = zen_agent_core::initialize_workspace_local_profile(&temp_root)?;
    seed_default_skill_descriptors(&layout)?;
    let database_url = format!(
        "sqlite://{}",
        temp_root
            .join("approval-expiry.sqlite3")
            .to_string_lossy()
            .replace('\\', "/")
    );
    let mut config = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;
    config.database_url = database_url.clone();
    config.scheduler.enabled = false;

    let (endpoint, shutdown_tx, server_task) =
        spawn_service_with_resolved_config(config.clone()).await?;
    let mut sessions = SessionControlClient::connect(endpoint.clone()).await?;
    let started = sessions
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    // The dedicated ACP route owns AckOnAccept / ACP_V0150_FAIL_CLOSED.
    // Unary early-acks PLANNED; approval id comes from session snapshot after park.
    // Second approval uses another session because the parked turn stays busy.
    let waiting_ack = sessions
        .submit_acp_prompt(SubmitPromptRequest {
            subagent_preset: None,
            interaction_capabilities: Vec::new(),
            session_id: started.session_id.clone(),
            prompt_text: "approval:deploy prod".to_owned(),
            skill_names: Vec::new(),
            turn_id: Uuid::new_v4().to_string(),
        })
        .await?
        .into_inner();
    assert_eq!(waiting_ack.task_lifecycle_state, "PLANNED");
    let waiting = wait_for_session_waiting_approval(&mut sessions, &started.session_id).await?;
    let crash_session = sessions
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    let crash_ack = sessions
        .submit_acp_prompt(SubmitPromptRequest {
            subagent_preset: None,
            interaction_capabilities: Vec::new(),
            session_id: crash_session.session_id.clone(),
            prompt_text: "approval:restart recovery".to_owned(),
            skill_names: Vec::new(),
            turn_id: Uuid::new_v4().to_string(),
        })
        .await?
        .into_inner();
    assert_eq!(crash_ack.task_lifecycle_state, "PLANNED");
    let crash_window =
        wait_for_session_waiting_approval(&mut sessions, &crash_session.session_id).await?;
    let _ = shutdown_tx.send(());
    server_task.await??;

    use zen_agent_domain::{ApprovalRequestLifecycle, ApprovalTtlPolicy, ScopedApprovalRequestId};
    use zen_agent_ports::{
        ApprovalAuthorityStorePort, TransitionScopedRequestCommand, TransitionScopedRequestOutcome,
    };

    // Age both scoped Once requests without changing their TTL or waiting a minute.
    let url = fixture_database_url(&database_url).await?;
    let pool = sqlx::SqlitePool::connect(&url).await?;
    let aged = sqlx::query(
        "UPDATE scoped_approval_requests_v1
         SET created_at = strftime('%Y-%m-%dT%H:%M:%fZ', created_at, '-1 day'),
             updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', updated_at, '-1 day'),
             expires_at = strftime('%Y-%m-%dT%H:%M:%fZ', expires_at, '-1 day')
         WHERE request_id IN (?, ?) AND lifecycle_state = 'PENDING'",
    )
    .bind(&waiting.approval_request_id)
    .bind(&crash_window.approval_request_id)
    .execute(&pool)
    .await?;
    assert_eq!(aged.rows_affected(), 2);
    pool.close().await;

    // Simulate a crash after the authority transition but before task finalization.
    let authority = zen_agent_adapters::SqliteApprovalAuthorityStore::connect_v0200_fenced(
        &temp_root.join("approval-expiry.sqlite3"),
        ApprovalTtlPolicy::new(600, 28_800, 86_400)?,
    )
    .await?;
    let crash_id = ScopedApprovalRequestId::parse(&crash_window.approval_request_id)?;
    let crash = authority
        .get_scoped_request(&crash_id)
        .await?
        .expect("pending approval");
    let outcome = authority
        .transition_scoped_request(TransitionScopedRequestCommand {
            request_id: crash_id,
            expected_state: ApprovalRequestLifecycle::Pending,
            expected_updated_at: crash.updated_at,
            next_state: ApprovalRequestLifecycle::Expired,
            reason_code: "approval_expired_fail_closed".to_owned(),
            now: time::OffsetDateTime::now_utc(),
        })
        .await?;
    assert!(matches!(
        outcome,
        TransitionScopedRequestOutcome::Transitioned(_)
    ));
    drop(authority);

    let (endpoint, shutdown_tx, server_task) = spawn_service_with_resolved_config(config).await?;
    let mut tasks = TaskControlClient::connect(endpoint.clone()).await?;
    let task = tasks
        .get_task(GetTaskRequest {
            task_id: waiting.task_id,
        })
        .await?
        .into_inner()
        .task
        .expect("task");
    assert_eq!(task.lifecycle_state, "CANCELED");
    assert_eq!(task.latest_approval_request_state, "EXPIRED");
    let recovered = tasks
        .get_task(GetTaskRequest {
            task_id: crash_window.task_id,
        })
        .await?
        .into_inner()
        .task
        .expect("crash-window task");
    assert_eq!(recovered.lifecycle_state, "CANCELED");
    assert_eq!(recovered.latest_approval_request_state, "EXPIRED");

    let mut approvals = ApprovalControlClient::connect(endpoint).await?;
    let late = approvals
        .respond_approval(RespondApprovalRequest {
            approval_request_id: waiting.approval_request_id,
            decision: "approve".to_owned(),
            note: "too late".to_owned(),
            remember_for_profile: false,
            ..Default::default()
        })
        .await
        .expect_err("late approval must fail closed");
    assert_eq!(late.code(), tonic::Code::FailedPrecondition);
    assert_eq!(late.message(), "approval.request.conflict");

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_submit_prompt_applies_selected_skill_context() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    seed_default_skill_descriptors(&layout)?;
    let (endpoint, shutdown_tx, server_task) = spawn_profile_service(&layout.profile_dir).await?;
    let mut client = SessionControlClient::connect(endpoint.clone()).await?;

    let started = client
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    let reply = client
        .submit_prompt(SubmitPromptRequest {
            subagent_preset: None,
            interaction_capabilities: Vec::new(),
            session_id: started.session_id.clone(),
            prompt_text: "summarize".to_owned(),
            skill_names: vec!["skill.safe-execution".to_owned()],
            turn_id: String::new(),
        })
        .await?
        .into_inner();
    let diagnostics = DiagnosticsControlClient::connect(endpoint.clone())
        .await?
        .get_session_diagnostics(GetSessionDiagnosticsRequest {
            session_id: started.session_id,
            after_sequence_no: 0,
            limit: 12,
        })
        .await?
        .into_inner();

    assert_eq!(
        reply.applied_skills,
        vec!["skill.safe-execution".to_owned()]
    );
    assert!(diagnostics
        .runtime_events
        .iter()
        .any(|event| event.event_type == "SkillContextAttached"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_approval_correlation_rejects_partial_and_mismatch_then_accepts_match() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut session_client = SessionControlClient::connect(endpoint.clone()).await?;
    let mut approval_client = ApprovalControlClient::connect(endpoint.clone()).await?;

    let started = session_client
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    let waiting = session_client
        .submit_prompt(SubmitPromptRequest {
            subagent_preset: None,
            interaction_capabilities: Vec::new(),
            session_id: started.session_id.clone(),
            prompt_text: "approval:deploy prod".to_owned(),
            skill_names: vec![],
            turn_id: String::new(),
        })
        .await?
        .into_inner();

    assert_eq!(waiting.task_lifecycle_state, "WAITING_APPROVAL");
    assert!(!waiting.approval_request_id.is_empty());
    assert_eq!(waiting.approval_request_state, "PENDING");

    let diagnostics = DiagnosticsControlClient::connect(endpoint.clone())
        .await?
        .get_session_diagnostics(GetSessionDiagnosticsRequest {
            session_id: started.session_id.clone(),
            after_sequence_no: 0,
            limit: 100,
        })
        .await?
        .into_inner();
    let required_event = diagnostics
        .runtime_events
        .iter()
        .find(|event| event.event_type == "ApprovalRequired")
        .expect("ApprovalRequired event");
    let required: ApprovalRequiredPayload = serde_json::from_str(&required_event.payload_json)?;
    let tool_call_id = required.tool_call_id;

    let fetched = session_client
        .get_session(GetSessionRequest {
            session_id: started.session_id.clone(),
        })
        .await?
        .into_inner();
    assert_eq!(
        fetched.latest_approval_request_id,
        waiting.approval_request_id
    );
    assert_eq!(fetched.latest_approval_request_state, "PENDING");

    let unknown_scope = approval_client
        .respond_approval(RespondApprovalRequest {
            approval_request_id: waiting.approval_request_id.clone(),
            decision: "deny".to_owned(),
            note: "unknown scope".to_owned(),
            approval_scope: 99,
            ..Default::default()
        })
        .await
        .expect_err("unknown approval scope must fail closed");
    assert_eq!(unknown_scope.code(), tonic::Code::InvalidArgument);

    let partial = approval_client
        .respond_approval(RespondApprovalRequest {
            approval_request_id: waiting.approval_request_id.clone(),
            decision: "deny".to_owned(),
            note: "partial correlation".to_owned(),
            remember_for_profile: false,
            session_id: started.session_id.clone(),
            turn_id: String::new(),
            tool_call_id: String::new(),
            request_id: String::new(),
            approval_scope: ApprovalScopeValue::Once as i32,
        })
        .await
        .expect_err("partial correlation must fail");
    assert_eq!(partial.code(), tonic::Code::InvalidArgument);
    assert_eq!(partial.message(), "approval.correlation.partial");

    let mismatched = approval_client
        .respond_approval(RespondApprovalRequest {
            approval_request_id: waiting.approval_request_id.clone(),
            decision: "deny".to_owned(),
            note: "wrong turn".to_owned(),
            remember_for_profile: false,
            session_id: started.session_id.clone(),
            turn_id: "wrong-turn".to_owned(),
            tool_call_id: tool_call_id.clone(),
            request_id: Uuid::new_v4().to_string(),
            approval_scope: 0,
        })
        .await
        .expect_err("mismatched correlation must fail");
    assert_eq!(mismatched.code(), tonic::Code::FailedPrecondition);
    assert_eq!(mismatched.message(), "approval.correlation.mismatch");

    let still_pending = session_client
        .get_session(GetSessionRequest {
            session_id: started.session_id.clone(),
        })
        .await?
        .into_inner();
    assert_eq!(still_pending.latest_approval_request_state, "PENDING");

    let request_id = Uuid::new_v4().to_string();
    let resolved = approval_client
        .respond_approval(RespondApprovalRequest {
            approval_request_id: waiting.approval_request_id.clone(),
            decision: "approve".to_owned(),
            note: "ship it".to_owned(),
            remember_for_profile: false,
            session_id: started.session_id.clone(),
            turn_id: waiting.turn_id.clone(),
            tool_call_id: tool_call_id.clone(),
            request_id: request_id.clone(),
            approval_scope: 0,
        })
        .await?
        .into_inner();

    assert_eq!(resolved.approval_state, "APPROVED");
    assert_eq!(resolved.task_lifecycle_state, "COMPLETED");
    assert_eq!(resolved.session_id, started.session_id);
    assert_eq!(resolved.turn_id, waiting.turn_id);
    assert_eq!(resolved.tool_call_id, tool_call_id);
    assert_eq!(resolved.request_id, request_id);
    assert_eq!(resolved.effective_scope, ApprovalScopeValue::Once as i32);

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_get_session_transcript_returns_backend_projected_messages() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut client = SessionControlClient::connect(endpoint.clone()).await?;

    let started = client
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    client
        .submit_prompt(SubmitPromptRequest {
            subagent_preset: None,
            interaction_capabilities: Vec::new(),
            session_id: started.session_id.clone(),
            prompt_text: "hello world".to_owned(),
            skill_names: vec![],
            turn_id: String::new(),
        })
        .await?;

    let transcript = client
        .get_session_transcript(GetSessionTranscriptRequest {
            session_id: started.session_id.clone(),
        })
        .await?
        .into_inner();

    assert_eq!(transcript.items.len(), 2);
    assert_eq!(transcript.items[0].role, "user");
    assert_eq!(transcript.items[1].role, "assistant");
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_denied_tool_approval_returns_contract_visible_transcript() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut session_client = SessionControlClient::connect(endpoint.clone()).await?;
    let mut approval_client = ApprovalControlClient::connect(endpoint.clone()).await?;

    let started = session_client
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    let waiting = session_client
        .submit_prompt(SubmitPromptRequest {
            subagent_preset: None,
            interaction_capabilities: Vec::new(),
            session_id: started.session_id.clone(),
            prompt_text: "tool:native.fs.write {\"path\":\"note.txt\",\"content\":\"blocked\"}"
                .to_owned(),
            skill_names: vec![],
            turn_id: String::new(),
        })
        .await?
        .into_inner();

    let denied = approval_client
        .respond_approval(RespondApprovalRequest {
            approval_request_id: waiting.approval_request_id.clone(),
            decision: "deny".to_owned(),
            note: "not safe".to_owned(),
            remember_for_profile: false,
            ..Default::default()
        })
        .await?
        .into_inner();
    assert_eq!(denied.approval_state, "DENIED");
    assert_eq!(denied.task_lifecycle_state, "CANCELED");

    let transcript = session_client
        .get_session_transcript(GetSessionTranscriptRequest {
            session_id: started.session_id,
        })
        .await?
        .into_inner();

    assert!(transcript
        .items
        .iter()
        .any(|item| { item.role == "tool" && item.text.contains("approval_denied") }));
    assert!(transcript
        .items
        .iter()
        .any(|item| { item.role == "assistant" && item.text.contains("stub-approval-denied:") }));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_watch_session_events_streams_new_persisted_runtime_events() -> Result<()> {
    use tokio::time::{timeout, Duration};

    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut watcher = SessionControlClient::connect(endpoint.clone()).await?;
    let mut submitter = SessionControlClient::connect(endpoint.clone()).await?;

    let started = submitter
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    let mut stream = watcher
        .watch_session_events(WatchSessionEventsRequest {
            session_id: started.session_id.clone(),
            after_sequence_no: 1,
            replay_limit: 0,
        })
        .await?
        .into_inner();

    submitter
        .submit_prompt(SubmitPromptRequest {
            subagent_preset: None,
            interaction_capabilities: Vec::new(),
            session_id: started.session_id.clone(),
            prompt_text: "hello world".to_owned(),
            skill_names: vec![],
            turn_id: String::new(),
        })
        .await?;

    let mut seen = Vec::new();
    for _ in 0..32 {
        let event = timeout(Duration::from_secs(5), stream.message())
            .await??
            .unwrap();
        seen.push(event.event_type);
        if seen.iter().any(|kind| kind == "AssistantTurnCompleted") {
            break;
        }
    }

    assert!(
        seen.iter().any(|kind| kind == "UserPromptSubmitted"),
        "missing UserPromptSubmitted in {seen:?}"
    );
    assert!(
        seen.iter().any(|kind| kind == "TaskStateChanged"),
        "missing TaskStateChanged in {seen:?}"
    );
    assert!(
        seen.iter().any(|kind| kind == "AssistantTurnCompleted"),
        "missing AssistantTurnCompleted in {seen:?}"
    );
    drop(stream);
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_submit_prompt_streams_tool_activity_for_tool_prompt() -> Result<()> {
    use tokio::time::{timeout, Duration};

    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut watcher = SessionControlClient::connect(endpoint.clone()).await?;
    let mut submitter = SessionControlClient::connect(endpoint.clone()).await?;

    let started = submitter
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    let mut stream = watcher
        .watch_session_events(WatchSessionEventsRequest {
            session_id: started.session_id.clone(),
            after_sequence_no: 1,
            replay_limit: 0,
        })
        .await?
        .into_inner();

    submitter
        .submit_prompt(SubmitPromptRequest {
            subagent_preset: None,
            interaction_capabilities: Vec::new(),
            session_id: started.session_id.clone(),
            prompt_text: "tool:native.echo {\"text\":\"hello world\"}".to_owned(),
            skill_names: vec![],
            turn_id: String::new(),
        })
        .await?;

    let mut seen = Vec::new();
    for _ in 0..20 {
        let event = timeout(Duration::from_secs(2), stream.message())
            .await??
            .unwrap();
        seen.push(event.event_type);
        if seen.iter().any(|kind| kind == "AssistantTurnCompleted") {
            break;
        }
    }

    assert!(seen.iter().any(|kind| kind == "UserPromptSubmitted"));
    assert!(seen.iter().any(|kind| kind == "PolicyDecisionRecorded"));
    assert!(seen.iter().any(|kind| kind == "SandboxProfileSelected"));
    assert!(seen.iter().any(|kind| kind == "TaskStateChanged"));
    assert!(seen.iter().any(|kind| kind == "ToolCallRequested"));
    assert!(seen.iter().any(|kind| kind == "ToolCallStarted"));
    assert!(seen.iter().any(|kind| kind == "ToolCallCompleted"));
    assert!(seen.iter().any(|kind| kind == "BudgetCharged"));
    assert!(seen.iter().any(|kind| kind == "AssistantTurnCompleted"));

    drop(stream);
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_legacy_tool_requires_policy_approval_then_executes_after_approval() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut session_client = SessionControlClient::connect(endpoint.clone()).await?;
    let mut approval_client = ApprovalControlClient::connect(endpoint.clone()).await?;

    let started = session_client
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    let submitted = session_client
        .submit_prompt(SubmitPromptRequest {
            subagent_preset: None,
            interaction_capabilities: Vec::new(),
            session_id: started.session_id.clone(),
            prompt_text: "tool:legacy.echo hello".to_owned(),
            skill_names: vec![],
            turn_id: String::new(),
        })
        .await?
        .into_inner();

    assert_eq!(submitted.task_lifecycle_state, "WAITING_APPROVAL");
    assert_eq!(submitted.approval_request_state, "PENDING");

    let approved = approval_client
        .respond_approval(RespondApprovalRequest {
            approval_request_id: submitted.approval_request_id,
            decision: "approve".to_owned(),
            note: "ok".to_owned(),
            remember_for_profile: false,
            ..Default::default()
        })
        .await?
        .into_inner();

    assert_eq!(approved.task_lifecycle_state, "COMPLETED");

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_interrupt_session_blocks_submit_until_resume() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut client = SessionControlClient::connect(endpoint.clone()).await?;

    let started = client
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    let interrupted = client
        .interrupt_session(InterruptSessionRequest {
            session_id: started.session_id.clone(),
        })
        .await?
        .into_inner();

    assert_eq!(interrupted.lifecycle_state, "INTERRUPTED");

    let err = client
        .submit_prompt(SubmitPromptRequest {
            subagent_preset: None,
            interaction_capabilities: Vec::new(),
            session_id: started.session_id.clone(),
            prompt_text: "hello world".to_owned(),
            skill_names: vec![],
            turn_id: String::new(),
        })
        .await
        .expect_err("submit should fail while interrupted");
    assert_eq!(err.code(), tonic::Code::FailedPrecondition);

    let resumed = client
        .resume_session(ResumeSessionRequest {
            session_id: started.session_id.clone(),
        })
        .await?
        .into_inner();
    assert_eq!(resumed.lifecycle_state, "IDLE");

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_reconnect_replays_missed_interrupt_and_resume_events_from_sequence_cursor(
) -> Result<()> {
    use tokio::time::{timeout, Duration};

    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut operator = SessionControlClient::connect(endpoint.clone()).await?;
    let mut watcher = SessionControlClient::connect(endpoint.clone()).await?;

    let started = operator
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    let mut stream = watcher
        .watch_session_events(WatchSessionEventsRequest {
            session_id: started.session_id.clone(),
            after_sequence_no: 1,
            replay_limit: 0,
        })
        .await?
        .into_inner();

    operator
        .interrupt_session(InterruptSessionRequest {
            session_id: started.session_id.clone(),
        })
        .await?;
    let interrupted = timeout(Duration::from_secs(2), stream.message())
        .await??
        .unwrap();
    assert_eq!(interrupted.event_type, "SessionInterrupted");
    let last_seen = interrupted.sequence_no;
    drop(stream);

    operator
        .resume_session(ResumeSessionRequest {
            session_id: started.session_id.clone(),
        })
        .await?;

    let mut reconnect_stream = watcher
        .watch_session_events(WatchSessionEventsRequest {
            session_id: started.session_id.clone(),
            after_sequence_no: last_seen,
            replay_limit: 0,
        })
        .await?
        .into_inner();
    let resumed = timeout(Duration::from_secs(2), reconnect_stream.message())
        .await??
        .unwrap();

    assert_eq!(resumed.event_type, "SessionResumed");
    drop(reconnect_stream);
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_reconnect_after_resume_preserves_pending_approval_snapshot() -> Result<()> {
    use tokio::time::{timeout, Duration};

    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut operator = SessionControlClient::connect(endpoint.clone()).await?;
    let mut watcher = SessionControlClient::connect(endpoint.clone()).await?;

    let started = operator
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    let submitted = operator
        .submit_prompt(SubmitPromptRequest {
            subagent_preset: None,
            interaction_capabilities: Vec::new(),
            session_id: started.session_id.clone(),
            prompt_text: "approval:deploy prod".to_owned(),
            skill_names: vec![],
            turn_id: String::new(),
        })
        .await?
        .into_inner();
    assert_eq!(submitted.task_lifecycle_state, "WAITING_APPROVAL");
    assert_eq!(submitted.approval_request_state, "PENDING");

    let cursor_after_approval = submitted.runtime_event_count;
    operator
        .interrupt_session(InterruptSessionRequest {
            session_id: started.session_id.clone(),
        })
        .await?;
    operator
        .resume_session(ResumeSessionRequest {
            session_id: started.session_id.clone(),
        })
        .await?;

    let mut stream = watcher
        .watch_session_events(WatchSessionEventsRequest {
            session_id: started.session_id.clone(),
            after_sequence_no: cursor_after_approval,
            replay_limit: 8,
        })
        .await?
        .into_inner();

    let first = timeout(Duration::from_secs(2), stream.message())
        .await??
        .expect("interrupted event");
    let second = timeout(Duration::from_secs(2), stream.message())
        .await??
        .expect("resumed event");
    assert_eq!(first.event_type, "SessionInterrupted");
    assert_eq!(second.event_type, "SessionResumed");
    assert_eq!(first.replay_kind, "REPLAY");
    assert_eq!(second.replay_kind, "REPLAY");
    drop(stream);

    let fetched = operator
        .get_session(GetSessionRequest {
            session_id: started.session_id.clone(),
        })
        .await?
        .into_inner();

    assert_eq!(fetched.lifecycle_state, "IDLE");
    assert_eq!(fetched.latest_task_id, submitted.task_id);
    assert_eq!(fetched.latest_task_lifecycle_state, "WAITING_APPROVAL");
    assert_eq!(
        fetched.latest_approval_request_id,
        submitted.approval_request_id
    );
    assert_eq!(fetched.latest_approval_request_state, "PENDING");

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_cancel_pending_approval_while_interrupted_converges_after_resume() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut session = SessionControlClient::connect(endpoint.clone()).await?;
    let mut task = TaskControlClient::connect(endpoint.clone()).await?;

    let started = session
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    let submitted = session
        .submit_prompt(SubmitPromptRequest {
            subagent_preset: None,
            interaction_capabilities: Vec::new(),
            session_id: started.session_id.clone(),
            prompt_text: "approval:deploy prod".to_owned(),
            skill_names: vec![],
            turn_id: String::new(),
        })
        .await?
        .into_inner();

    session
        .interrupt_session(InterruptSessionRequest {
            session_id: started.session_id.clone(),
        })
        .await?;
    let canceled = task
        .cancel_task(CancelTaskRequest {
            task_id: submitted.task_id.clone(),
            note: "operator canceled while interrupted".to_owned(),
        })
        .await?
        .into_inner()
        .task
        .expect("task snapshot");
    let resumed = session
        .resume_session(ResumeSessionRequest {
            session_id: started.session_id.clone(),
        })
        .await?
        .into_inner();
    let fetched = session
        .get_session(GetSessionRequest {
            session_id: started.session_id.clone(),
        })
        .await?
        .into_inner();

    assert_eq!(canceled.lifecycle_state, "CANCELED");
    assert_eq!(canceled.latest_approval_request_state, "DENIED");
    assert_eq!(resumed.lifecycle_state, "IDLE");
    assert_eq!(fetched.latest_task_lifecycle_state, "CANCELED");
    assert_eq!(fetched.latest_approval_request_state, "DENIED");

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn task_graph_grpc_create_review_inspect_cancel_and_resume_projection() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut session = SessionControlClient::connect(endpoint.clone()).await?;
    let mut tasks = TaskControlClient::connect(endpoint.clone()).await?;

    let started = session
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    let parent = session
        .submit_prompt(SubmitPromptRequest {
            subagent_preset: None,
            interaction_capabilities: Vec::new(),
            session_id: started.session_id,
            prompt_text: "parent graph task".to_owned(),
            skill_names: vec![],
            turn_id: String::new(),
        })
        .await?
        .into_inner();

    let plan = tasks
        .create_delegated_task_plan(CreateDelegatedTaskPlanRequest {
            parent_task_id: parent.task_id.clone(),
            goal: "child graph goal".to_owned(),
            requested_toolsets: vec!["core".to_owned()],
            requested_sandbox_capabilities: vec!["workspace_read".to_owned()],
            requested_budget_cap_units: 1,
            requested_approval_posture: "parent_or_stricter".to_owned(),
            operator_reason: "grpc delegated child".to_owned(),
        })
        .await?
        .into_inner()
        .plan
        .expect("delegated plan");
    assert_eq!(plan.state, "drafted");
    assert_eq!(
        plan.scope.as_ref().expect("scope").redaction_marker,
        "names_only"
    );

    let approved = tasks
        .review_delegated_task_plan(ReviewDelegatedTaskPlanRequest {
            plan_id: plan.plan_id,
            decision: "APPROVED".to_owned(),
            operator_reason: "grpc approved child".to_owned(),
        })
        .await?
        .into_inner()
        .plan
        .expect("approved plan");
    let child_task_id = approved.child_task_id.clone();
    assert_eq!(approved.state, "approved");
    assert!(!child_task_id.is_empty());

    let graph = tasks
        .get_task_graph(GetTaskGraphRequest {
            task_id: parent.task_id.clone(),
        })
        .await?
        .into_inner()
        .graph
        .expect("graph");
    assert_eq!(graph.root_task_id, parent.task_id);
    assert_eq!(graph.child_count, 1);
    assert_eq!(graph.running_child_count, 1);
    assert_eq!(graph.progress_state, "children_running");
    assert_eq!(graph.redaction_marker, "names_only");

    let listed = tasks
        .list_task_graphs(ListTaskGraphsRequest { limit: 10 })
        .await?
        .into_inner();
    assert!(listed
        .graphs
        .iter()
        .any(|graph| graph.inspected_task_id == parent.task_id));

    let canceled = tasks
        .cancel_child_task(CancelChildTaskRequest {
            child_task_id: child_task_id.clone(),
            note: "grpc cancel child".to_owned(),
        })
        .await?
        .into_inner()
        .graph
        .expect("canceled graph");
    assert_eq!(canceled.canceled_child_count, 1);
    assert_eq!(canceled.children[0].task_id, child_task_id);

    let projection = tasks
        .resume_parent_from_task_graph(ResumeParentFromTaskGraphRequest {
            parent_task_id: parent.task_id,
            operator_reason: "grpc resume projection".to_owned(),
        })
        .await?
        .into_inner()
        .projection
        .expect("projection");
    assert_eq!(projection.canceled_child_count, 1);
    assert_eq!(projection.redaction_marker, "names_only");
    assert!(projection.bounded_output_summary[0].contains("child="));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_background_prompt_completes_after_scheduler_tick_without_client_connection(
) -> Result<()> {
    use tokio::time::{sleep, Duration};

    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut client = SessionControlClient::connect(endpoint.clone()).await?;

    let started = client
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    let submitted = client
        .submit_prompt(SubmitPromptRequest {
            subagent_preset: None,
            interaction_capabilities: Vec::new(),
            session_id: started.session_id.clone(),
            prompt_text: "background:echo hello world".to_owned(),
            skill_names: vec![],
            turn_id: String::new(),
        })
        .await?
        .into_inner();

    assert_eq!(submitted.task_lifecycle_state, "PLANNED");
    assert!(!submitted.background_job_id.is_empty());

    drop(client);

    let mut observer = SessionControlClient::connect(endpoint.clone()).await?;
    let mut fetched = None;
    for _ in 0..10 {
        let session = observer
            .get_session(GetSessionRequest {
                session_id: started.session_id.clone(),
            })
            .await?
            .into_inner();
        if session.latest_task_lifecycle_state == "COMPLETED"
            && session.latest_background_job_state == "SUCCEEDED"
        {
            fetched = Some(session);
            break;
        }
        sleep(Duration::from_millis(100)).await;
    }
    let fetched = fetched
        .unwrap_or_else(|| panic!("session did not converge to completed background success"));

    assert_eq!(fetched.latest_task_lifecycle_state, "COMPLETED");
    assert_eq!(fetched.latest_background_job_state, "SUCCEEDED");

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_watch_session_events_streams_background_job_progress() -> Result<()> {
    use tokio::time::{timeout, Duration};

    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut watcher = SessionControlClient::connect(endpoint.clone()).await?;
    let mut submitter = SessionControlClient::connect(endpoint.clone()).await?;

    let started = submitter
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    let mut stream = watcher
        .watch_session_events(WatchSessionEventsRequest {
            session_id: started.session_id.clone(),
            after_sequence_no: 1,
            replay_limit: 0,
        })
        .await?
        .into_inner();

    submitter
        .submit_prompt(SubmitPromptRequest {
            subagent_preset: None,
            interaction_capabilities: Vec::new(),
            session_id: started.session_id.clone(),
            prompt_text: "background:echo hello world".to_owned(),
            skill_names: vec![],
            turn_id: String::new(),
        })
        .await?;

    let mut seen = Vec::new();
    for _ in 0..10 {
        let event = timeout(Duration::from_secs(2), stream.message())
            .await??
            .unwrap();
        seen.push(event.event_type);
        if seen.iter().any(|kind| kind == "BackgroundJobCompleted") {
            break;
        }
    }

    assert!(seen.iter().any(|kind| kind == "UserPromptSubmitted"));
    assert!(seen.iter().any(|kind| kind == "BackgroundJobScheduled"));
    assert!(seen.iter().any(|kind| kind == "BackgroundJobStarted"));
    assert!(seen.iter().any(|kind| kind == "AssistantTurnCompleted"));
    assert!(seen.iter().any(|kind| kind == "BackgroundJobCompleted"));

    drop(stream);
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_list_tasks_returns_cross_session_task_snapshots() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut session = SessionControlClient::connect(endpoint.clone()).await?;
    let mut tasks = TaskControlClient::connect(endpoint.clone()).await?;

    let first = session
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    let second = session
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    let older = session
        .submit_prompt(SubmitPromptRequest {
            subagent_preset: None,
            interaction_capabilities: Vec::new(),
            session_id: first.session_id.clone(),
            prompt_text: "hello world".to_owned(),
            skill_names: vec![],
            turn_id: String::new(),
        })
        .await?
        .into_inner();
    let newer = session
        .submit_prompt(SubmitPromptRequest {
            subagent_preset: None,
            interaction_capabilities: Vec::new(),
            session_id: second.session_id.clone(),
            prompt_text: "approval:deploy prod".to_owned(),
            skill_names: vec![],
            turn_id: String::new(),
        })
        .await?
        .into_inner();

    let listed = tasks.list_tasks(ListTasksRequest {}).await?.into_inner();

    assert_eq!(listed.tasks.len(), 2);
    assert_eq!(listed.tasks[0].task_id, newer.task_id);
    assert_eq!(listed.tasks[1].task_id, older.task_id);

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_session_diagnostics_returns_budget_and_recent_runtime_events() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;
    submit_prompt(
        endpoint.clone(),
        session_id.clone(),
        "tool:native.echo {\"text\":\"hello diagnostics\"}",
    )
    .await?;

    let mut diagnostics = DiagnosticsControlClient::connect(endpoint.clone()).await?;
    let reply = diagnostics
        .get_session_diagnostics(GetSessionDiagnosticsRequest {
            session_id,
            after_sequence_no: 1,
            limit: 8,
        })
        .await?
        .into_inner();

    assert!(reply.budget_usage.is_some());
    assert!(reply
        .runtime_events
        .iter()
        .any(|event| event.event_type == "ToolCallCompleted"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_model_reliability_diagnostics_projects_typed_journal() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;
    submit_prompt(endpoint.clone(), session_id.clone(), "hello reliability").await?;

    let mut diagnostics = DiagnosticsControlClient::connect(endpoint).await?;
    let reply = diagnostics
        .get_session_diagnostics(GetSessionDiagnosticsRequest {
            session_id,
            after_sequence_no: u64::MAX,
            limit: 1,
        })
        .await?
        .into_inner();

    let reliability = reply.model_reliability.expect("model reliability snapshot");
    assert!(reliability.transient_recovery_enabled);
    assert_eq!(reliability.max_attempts_per_provider, 3);
    assert_eq!(reliability.max_total_attempts, 5);
    assert!(!reliability.fallback_enabled);
    assert!(reliability.active_attempt_id.is_empty());
    assert_eq!(reliability.recovery_path, "completed");

    let terminal = reply
        .assistant_terminal
        .expect("assistant terminal snapshot");
    assert_eq!(terminal.category, "completed");
    assert!(terminal.display_message.is_empty());
    assert!(!terminal.partial_output_preserved);

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_approval_safety_and_remembered_approvals_smoke() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut session_client = SessionControlClient::connect(endpoint.clone()).await?;
    let mut approval_client = ApprovalControlClient::connect(endpoint.clone()).await?;
    let mut diagnostics_client = DiagnosticsControlClient::connect(endpoint.clone()).await?;

    let started = session_client
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    let denied = session_client
        .submit_prompt(SubmitPromptRequest {
            subagent_preset: None,
            interaction_capabilities: Vec::new(),
            session_id: started.session_id.clone(),
            prompt_text: "tool:native.shell.run {\"command\":\"echo hello\"}".to_owned(),
            skill_names: vec![],
            turn_id: String::new(),
        })
        .await
        .expect_err("unconfigured shell must fail before approval");
    assert_eq!(denied.code(), tonic::Code::Internal);
    assert_eq!(denied.message(), "sandbox.backend_unavailable");
    assert!(approval_client
        .list_remembered_approvals(ListRememberedApprovalsRequest {})
        .await?
        .into_inner()
        .decisions
        .is_empty());

    // Workspace writes offer a reusable session grant on the scoped authority.
    let started = session_client
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    let waiting = session_client
        .submit_prompt(SubmitPromptRequest {
            session_id: started.session_id.clone(),
            prompt_text: r#"tool:native.fs.write {"path":"session-note.txt","content":"approved"}"#
                .to_owned(),
            ..Default::default()
        })
        .await?
        .into_inner();
    assert_eq!(waiting.task_lifecycle_state, "WAITING_APPROVAL");

    let diagnostics = diagnostics_client
        .get_session_diagnostics(GetSessionDiagnosticsRequest {
            session_id: started.session_id,
            after_sequence_no: 0,
            limit: 32,
        })
        .await?
        .into_inner();
    let latest_approval = diagnostics.latest_approval.expect("latest approval");
    assert_eq!(
        latest_approval.approval_request_id,
        waiting.approval_request_id
    );
    assert_eq!(latest_approval.requested_action, "native.fs.write");
    assert!(latest_approval
        .reason
        .contains("policy_tool_workspace_session"));
    assert!(latest_approval.command.is_none());
    assert!(latest_approval.path.is_none());
    assert!(latest_approval.workspace_root.is_none());
    assert!(latest_approval.authorization_root.is_none());
    assert!(latest_approval.working_directory.is_none());
    assert!(latest_approval.pattern_key.is_empty());
    assert_eq!(
        latest_approval.remembered_decision_state,
        "SCOPED_AUTHORITY"
    );

    let approved = approval_client
        .respond_approval(RespondApprovalRequest {
            approval_request_id: waiting.approval_request_id,
            decision: "approve".to_owned(),
            note: "allow for this session".to_owned(),
            approval_scope: ApprovalScopeValue::Session as i32,
            ..Default::default()
        })
        .await?
        .into_inner();
    assert_eq!(approved.effective_scope, ApprovalScopeValue::Session as i32);
    assert_eq!(approved.task_lifecycle_state, "COMPLETED");

    let remembered = approval_client
        .list_remembered_approvals(ListRememberedApprovalsRequest {})
        .await?
        .into_inner();
    assert_eq!(remembered.decisions.len(), 1);
    assert!(remembered.decisions[0]
        .pattern_key
        .contains("native.fs.write"));

    let revoked = approval_client
        .revoke_remembered_approval(RevokeRememberedApprovalRequest {
            remembered_approval_id: remembered.decisions[0].remembered_approval_id.clone(),
        })
        .await?
        .into_inner();
    assert!(revoked.revoked);
    assert!(approval_client
        .list_remembered_approvals(ListRememberedApprovalsRequest {})
        .await?
        .into_inner()
        .decisions
        .is_empty());

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_watch_session_events_replays_with_limit_and_cursor_metadata() -> Result<()> {
    use tokio::time::{timeout, Duration};

    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut session = SessionControlClient::connect(endpoint.clone()).await?;
    let started = session
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    session
        .submit_prompt(SubmitPromptRequest {
            subagent_preset: None,
            interaction_capabilities: Vec::new(),
            session_id: started.session_id.clone(),
            prompt_text: "hello bounded replay".to_owned(),
            skill_names: vec![],
            turn_id: String::new(),
        })
        .await?;

    let mut stream = session
        .watch_session_events(WatchSessionEventsRequest {
            session_id: started.session_id.clone(),
            after_sequence_no: 1,
            replay_limit: 2,
        })
        .await?
        .into_inner();

    let first = timeout(Duration::from_secs(2), stream.message())
        .await??
        .unwrap();
    let second = timeout(Duration::from_secs(2), stream.message())
        .await??
        .unwrap();

    assert_eq!(first.replay_kind, "REPLAY");
    assert_eq!(second.replay_kind, "REPLAY");
    assert_eq!(first.requested_after_sequence_no, 1);
    assert!(second.latest_sequence_no >= second.sequence_no);
    assert!(!first.stream_terminal);

    drop(stream);
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_watch_session_events_returns_terminal_marker_for_cursor_beyond_latest() -> Result<()>
{
    use tokio::time::{timeout, Duration};

    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut client = SessionControlClient::connect(endpoint.clone()).await?;
    let started = client
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();

    let mut stream = client
        .watch_session_events(WatchSessionEventsRequest {
            session_id: started.session_id.clone(),
            after_sequence_no: started.runtime_event_count + 99,
            replay_limit: 8,
        })
        .await?
        .into_inner();

    let terminal = timeout(Duration::from_secs(2), stream.message())
        .await??
        .expect("terminal cursor marker");

    assert_eq!(terminal.event_type, "WatchCursorOutOfRange");
    assert_eq!(terminal.replay_kind, "CURSOR_OUT_OF_RANGE");
    assert!(terminal.stream_terminal);
    assert_eq!(terminal.latest_sequence_no, started.runtime_event_count);
    assert_eq!(terminal.sequence_no, started.runtime_event_count);
    assert_eq!(
        terminal.requested_after_sequence_no,
        started.runtime_event_count + 99
    );
    assert!(terminal
        .payload_json
        .contains("requested cursor is beyond latest"));

    if let Ok(reply) = timeout(Duration::from_millis(250), stream.message()).await {
        assert!(reply?.is_none());
    }

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_watch_session_events_marks_bounded_replay_then_live_without_duplicate_cursor(
) -> Result<()> {
    use tokio::time::{timeout, Duration};

    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut operator = SessionControlClient::connect(endpoint.clone()).await?;
    let mut watcher = SessionControlClient::connect(endpoint.clone()).await?;
    let started = operator
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();

    operator
        .submit_prompt(SubmitPromptRequest {
            subagent_preset: None,
            interaction_capabilities: Vec::new(),
            session_id: started.session_id.clone(),
            prompt_text: "hello replay metadata".to_owned(),
            skill_names: vec![],
            turn_id: String::new(),
        })
        .await?;

    let mut stream = watcher
        .watch_session_events(WatchSessionEventsRequest {
            session_id: started.session_id.clone(),
            after_sequence_no: 1,
            replay_limit: 2,
        })
        .await?
        .into_inner();

    let first = timeout(Duration::from_secs(2), stream.message())
        .await??
        .unwrap();
    let second = timeout(Duration::from_secs(2), stream.message())
        .await??
        .unwrap();
    assert_eq!(first.replay_kind, "REPLAY");
    assert_eq!(second.replay_kind, "REPLAY");
    assert_eq!(first.requested_after_sequence_no, 1);
    assert!(second.sequence_no > first.sequence_no);

    drop(stream);
    let last_seen = second.sequence_no;

    operator
        .interrupt_session(InterruptSessionRequest {
            session_id: started.session_id.clone(),
        })
        .await?;

    let mut reconnect_stream = watcher
        .watch_session_events(WatchSessionEventsRequest {
            session_id: started.session_id.clone(),
            after_sequence_no: last_seen,
            replay_limit: 2,
        })
        .await?
        .into_inner();

    let live_or_replay = timeout(Duration::from_secs(2), reconnect_stream.message())
        .await??
        .unwrap();
    assert!(live_or_replay.sequence_no > last_seen);
    assert_eq!(live_or_replay.requested_after_sequence_no, last_seen);
    assert!(!live_or_replay.stream_terminal);
    assert!(matches!(
        live_or_replay.replay_kind.as_str(),
        "REPLAY" | "LIVE"
    ));

    drop(reconnect_stream);
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_session_diagnostics_reports_streaming_cursor_state() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;
    submit_prompt(
        endpoint.clone(),
        session_id.clone(),
        "hello streaming diagnostics",
    )
    .await?;

    let mut diagnostics = DiagnosticsControlClient::connect(endpoint.clone()).await?;
    let reply = diagnostics
        .get_session_diagnostics(GetSessionDiagnosticsRequest {
            session_id,
            after_sequence_no: 0,
            limit: 20,
        })
        .await?
        .into_inner();

    assert!(reply.latest_runtime_sequence_no > 1);
    assert!(!reply.latest_streaming_event_type.is_empty());
    assert!(reply
        .runtime_events
        .iter()
        .any(|event| event.event_type == "AssistantDelta"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_session_diagnostics_reports_m3_recovery_state() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;
    submit_prompt(endpoint.clone(), session_id.clone(), "hello m3 diagnostics").await?;

    let mut diagnostics = DiagnosticsControlClient::connect(endpoint.clone()).await?;
    let reply = diagnostics
        .get_session_diagnostics(GetSessionDiagnosticsRequest {
            session_id,
            after_sequence_no: 0,
            limit: 20,
        })
        .await?
        .into_inner();

    assert_eq!(reply.memory_recall_state, "SKIPPED");
    assert!(reply.latest_memory_recall_summary.is_empty());
    assert!(reply.memory_recall_citations.is_empty());
    assert!(!reply.latest_context_pressure_state.is_empty());
    assert!(!reply.recovery_projection_state.is_empty());
    assert_eq!(
        reply.latest_recovery_path,
        format!(
            "latest_recovery_path: projection={} memory_recall=SKIPPED",
            reply.recovery_projection_state
        )
    );
    assert_eq!(
        reply.latest_replay_rebuild_source,
        format!(
            "latest_replay_rebuild_source: projection={}",
            reply.recovery_projection_state
        )
    );

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_session_diagnostics_reports_v0_10_3_effective_units() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;
    let raw_prompt_sentinel = "v0.10.3 m4 effective units diagnostic fixture";
    submit_prompt(endpoint.clone(), session_id.clone(), raw_prompt_sentinel).await?;

    let mut diagnostics = DiagnosticsControlClient::connect(endpoint.clone()).await?;
    let reply = diagnostics
        .get_session_diagnostics(GetSessionDiagnosticsRequest {
            session_id,
            after_sequence_no: 0,
            limit: 20,
        })
        .await?
        .into_inner();

    assert!(reply.context_effective_units_before > 0);
    assert!(reply.context_effective_units_after > 0);
    assert!(reply.context_effective_units_after <= reply.context_effective_units_before);
    assert!(!reply.reduction_apply_mode.is_empty());
    assert!(!reply.reduction_apply_mode.contains(raw_prompt_sentinel));
    assert!(!reply
        .reduction_apply_degraded_reason
        .contains(raw_prompt_sentinel));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_session_diagnostics_maps_compression_retry_surface() -> Result<()> {
    let (endpoint, config, shutdown_tx, server_task) = spawn_test_server_with_config().await?;
    let service = RuntimeTestBuilder::sqlite()
        .with_database_url(fixture_database_url(&config.database_url).await?)
        .with_workspace_root(config.workspace_root.clone())
        .with_context_reduction_policy(ContextReductionPolicy {
            global_context_planner_enabled: false,
            global_context_planner_shadow_enabled: false,
            composable_reduction_pipeline_enabled: false,
            ..ContextReductionPolicy::default()
        })
        .build_with_chat_model(PromptTooLongThenSuccessModel::new(1))
        .await?
        .app;
    let started = service.session().start_session().await?;
    service
        .session()
        .submit_prompt(started.session_id.clone(), "trigger retry".to_owned())
        .await?;

    let mut diagnostics = DiagnosticsControlClient::connect(endpoint.clone()).await?;
    let reply = diagnostics
        .get_session_diagnostics(GetSessionDiagnosticsRequest {
            session_id: started.session_id,
            after_sequence_no: 0,
            limit: 64,
        })
        .await?
        .into_inner();

    assert_eq!(reply.latest_checkpoint_layer, "reactive_retry_compaction");
    assert!(reply.reactive_retry_available);
    assert_eq!(reply.latest_retry_state, "succeeded");
    assert!(reply.latest_retry_input_units_before >= reply.latest_retry_input_units_after);

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_get_readiness_returns_m3_shell_path_snapshot() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut diagnostics = DiagnosticsControlClient::connect(endpoint.clone()).await?;

    let reply = diagnostics
        .get_readiness(GetReadinessRequest {
            session_id: None,
            prompt_text: "tool:native.shell.run".to_owned(),
            skill_names: vec![],
            shell_command: "vim Cargo.toml".to_owned(),
            path: ".env".to_owned(),
        })
        .await?
        .into_inner();

    let snapshot = reply.snapshot.expect("readiness snapshot");
    assert_eq!(snapshot.side_effects, "none");
    assert!(snapshot
        .checks
        .iter()
        .any(|check| check.check_id == "shell.path_hardening"));
    assert!(snapshot
        .checks
        .iter()
        .any(|check| check.check_id == "skills.packages"));
    assert!(snapshot
        .checks
        .iter()
        .any(|check| check.check_id == "skills.lifecycle"));
    assert!(snapshot
        .checks
        .iter()
        .any(|check| check.reason_code == "readiness.path.sensitive_path"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn grpc_get_readiness_reports_provider_credential_metadata_without_secret() -> Result<()> {
    let _guard = env_lock();
    std::env::set_var("ZEN_AGENT_TEST_M2_PROVIDER_KEY", "sk-m2-grpc-secret");
    let (endpoint, shutdown_tx, server_task) =
        spawn_service_with_openai_compatible_profile("ZEN_AGENT_TEST_M2_PROVIDER_KEY").await?;
    let mut diagnostics = DiagnosticsControlClient::connect(endpoint.clone()).await?;

    let reply = diagnostics
        .get_readiness(GetReadinessRequest {
            session_id: None,
            prompt_text: String::new(),
            skill_names: vec![],
            shell_command: String::new(),
            path: String::new(),
        })
        .await?
        .into_inner();
    let serialized = format!("{reply:?}");
    let snapshot = reply.snapshot.expect("readiness snapshot");
    let credential = snapshot
        .checks
        .iter()
        .find(|check| check.check_id == "credential.metadata")
        .expect("credential check");

    assert_eq!(credential.category, "credential");
    assert!(credential
        .evidence_json
        .contains("provider.openai-compatible.default"));
    assert!(credential
        .evidence_json
        .contains("ZEN_AGENT_TEST_M2_PROVIDER_KEY"));
    assert!(credential.evidence_json.contains("redacted"));
    assert!(!credential.evidence_json.contains("sk-m2-grpc-secret"));
    assert!(!serialized.contains("sk-m2-grpc-secret"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    std::env::remove_var("ZEN_AGENT_TEST_M2_PROVIDER_KEY");
    Ok(())
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn grpc_managed_runtime_bootstrap_is_explicit_and_redacted() -> Result<()> {
    let _guard = env_lock();
    std::env::set_var("ZEN_AGENT_TEST_M3_PROVIDER_KEY", "sk-m3-provider-fixture");

    let (endpoint, shutdown_tx, server_task) =
        spawn_service_with_openai_compatible_profile("ZEN_AGENT_TEST_M3_PROVIDER_KEY").await?;
    let cache_dir =
        std::env::temp_dir().join(format!("zen-agent-grpc-runtime-cache-{}", Uuid::new_v4()));
    let mut diagnostics = DiagnosticsControlClient::connect(endpoint.clone()).await?;
    let reply = diagnostics
        .bootstrap_managed_runtime(BootstrapManagedRuntimeRequest {
            runtime_kind: "node".to_owned(),
            download_source: "fixture://node/v22.11.0".to_owned(),
            checksum: "sha256:d27aff054e6d17444ada89b4884c5064560e93f019b4d300e366d238973476af"
                .to_owned(),
            cache_dir: cache_dir.to_string_lossy().to_string(),
        })
        .await?
        .into_inner();

    assert!(reply.evidence_json.contains("\"runtime_kind\":\"node\""));
    assert!(reply.evidence_json.contains("\"side_effects\":\"none\""));
    assert!(reply
        .evidence_json
        .contains("\"state\":\"download_failed\""));
    assert_eq!(reply.source_policy_state.as_deref(), Some("blocked"));
    assert_eq!(
        reply.source_policy_reason_code.as_deref(),
        Some("runtime.source_policy.blocked")
    );
    assert!(!reply.evidence_json.contains("sk-m3-provider-fixture"));
    assert!(!reply.evidence_json.contains("C:\\Users"));
    assert!(!reply.evidence_json.contains("/home/"));
    assert!(!reply.evidence_json.contains("command rewrite"));
    assert!(!reply.evidence_json.contains("mcp"));
    assert!(!reply.evidence_json.contains("skill"));

    shutdown_tx.send(()).ok();
    server_task.await??;
    Ok(())
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn grpc_managed_runtime_status_is_service_owned_and_records_latest_bootstrap() -> Result<()> {
    let _guard = env_lock();
    std::env::set_var("ZEN_AGENT_TEST_M4_PROVIDER_KEY", "sk-m4-provider-fixture");

    let (endpoint, shutdown_tx, server_task) =
        spawn_service_with_openai_compatible_profile("ZEN_AGENT_TEST_M4_PROVIDER_KEY").await?;
    let cache_dir =
        std::env::temp_dir().join(format!("zen-agent-grpc-runtime-status-{}", Uuid::new_v4()));
    let mut runtime = RuntimeControlClient::connect(endpoint.clone()).await?;

    let listed = runtime
        .list_managed_runtimes(ListManagedRuntimesRequest {
            cache_dir: cache_dir.to_string_lossy().to_string(),
        })
        .await?
        .into_inner();
    assert_eq!(listed.runtimes.len(), 2);
    assert!(listed
        .runtimes
        .iter()
        .any(|runtime| runtime.runtime_kind == "node"));
    assert!(listed
        .runtimes
        .iter()
        .any(|runtime| runtime.runtime_kind == "python"));
    assert!(listed
        .runtimes
        .iter()
        .all(|runtime| runtime.side_effects == "none"));
    let serialized = format!("{listed:?}");
    assert!(!serialized.contains("sk-m4-provider-fixture"));
    assert!(!serialized.contains("C:\\Users"));
    assert!(!serialized.contains("/home/"));

    let bootstrap = runtime
        .bootstrap_managed_runtime(BootstrapManagedRuntimeRequest {
            runtime_kind: "node".to_owned(),
            download_source: "fixture://node/v22.11.0".to_owned(),
            checksum: String::new(),
            cache_dir: cache_dir.to_string_lossy().to_string(),
        })
        .await?
        .into_inner();
    assert!(bootstrap
        .evidence_json
        .contains("\"side_effects\":\"none\""));
    assert!(bootstrap
        .evidence_json
        .contains("\"state\":\"download_failed\""));
    assert_eq!(bootstrap.source_policy_state.as_deref(), Some("blocked"));
    assert_eq!(
        bootstrap.source_policy_reason_code.as_deref(),
        Some("runtime.source_policy.blocked")
    );

    let after_bootstrap = runtime
        .list_managed_runtimes(ListManagedRuntimesRequest {
            cache_dir: cache_dir.to_string_lossy().to_string(),
        })
        .await?
        .into_inner();
    let node = after_bootstrap
        .runtimes
        .iter()
        .find(|runtime| runtime.runtime_kind == "node")
        .expect("node status");
    assert_eq!(node.side_effects, "none");
    assert!(node.latest_bootstrap_reason_code.as_deref().is_some());
    assert_eq!(
        node.latest_bootstrap_reason_code.as_deref(),
        Some("runtime.source_policy.blocked")
    );
    assert!(!format!("{after_bootstrap:?}").contains("sk-m4-provider-fixture"));

    shutdown_tx.send(()).ok();
    server_task.await??;
    std::env::remove_var("ZEN_AGENT_TEST_M4_PROVIDER_KEY");
    Ok(())
}

#[tokio::test]
async fn grpc_source_policy_is_service_owned_and_restricted_by_default() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut runtime = RuntimeControlClient::connect(endpoint).await?;

    let reply = runtime
        .list_runtime_source_policies(zen_agent_proto::control::ListRuntimeSourcePoliciesRequest {})
        .await?
        .into_inner();

    assert_eq!(reply.policies.len(), 1);
    let policy = &reply.policies[0];
    assert_eq!(policy.policy_id, "runtime-source-default");
    assert!(policy.enabled);
    assert!(!policy.offline_mode);
    assert!(policy.rules.is_empty());
    let serialized = format!("{reply:?}");
    assert!(!serialized.contains("C:\\Users"));
    assert!(!serialized.contains("/home/"));

    shutdown_tx.send(()).ok();
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_dependency_preparation_is_proposal_only_and_run_disabled() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut runtime = RuntimeControlClient::connect(endpoint).await?;
    let request = zen_agent_proto::control::InspectDependencyPreparationRequest {
        manager: "npm".to_owned(),
        manifest_path_label: "missing-package.json".to_owned(),
        lockfile_path_label: Some("package-lock.json".to_owned()),
        dependency_root_label: Some("node_modules".to_owned()),
    };

    let inspected = runtime
        .inspect_dependency_preparation(request.clone())
        .await?
        .into_inner()
        .snapshot
        .expect("dependency snapshot");
    assert_eq!(inspected.manager, "npm");
    assert_eq!(inspected.state, "setup_needed");
    assert_eq!(inspected.reason_code, "dependency.prepare.setup_needed");

    let proposal = runtime
        .create_dependency_preparation_proposal(
            zen_agent_proto::control::CreateDependencyPreparationProposalRequest {
                manager: request.manager,
                manifest_path_label: request.manifest_path_label,
                lockfile_path_label: request.lockfile_path_label,
                dependency_root_label: request.dependency_root_label,
            },
        )
        .await?
        .into_inner()
        .proposal
        .expect("dependency proposal");
    assert_eq!(proposal.run_policy, "disabled");
    assert_eq!(
        proposal.command.as_ref().expect("command").executable,
        "npm"
    );
    assert_eq!(
        proposal.command.as_ref().expect("command").args,
        ["install"]
    );

    let reviewed = runtime
        .review_dependency_preparation_proposal(
            zen_agent_proto::control::ReviewDependencyPreparationProposalRequest {
                proposal_id: proposal.proposal_id.clone(),
                decision: "approve".to_owned(),
            },
        )
        .await?
        .into_inner()
        .proposal
        .expect("reviewed proposal");
    assert_eq!(reviewed.review_decision.as_deref(), Some("approved"));

    let run = runtime
        .run_dependency_preparation_proposal(
            zen_agent_proto::control::RunDependencyPreparationProposalRequest {
                proposal_id: proposal.proposal_id,
            },
        )
        .await?
        .into_inner();
    assert_eq!(run.state, "policy_blocked");
    assert_eq!(run.reason_code, "dependency.prepare.run_disabled");
    assert!(!format!("{run:?}").contains("C:\\Users"));
    assert!(!format!("{run:?}").contains("/home/"));

    shutdown_tx.send(()).ok();
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_runtime_cache_lifecycle_is_service_owned_and_explicit_cleanup() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut runtime = RuntimeControlClient::connect(endpoint).await?;
    let cache_dir =
        std::env::temp_dir().join(format!("zen-agent-grpc-cache-lifecycle-{}", Uuid::new_v4()));
    std::fs::create_dir_all(cache_dir.join("runtime-node/test-platform/20.x"))?;
    std::fs::create_dir_all(cache_dir.join("runtime-node/test-platform/22.x"))?;

    let listed = runtime
        .list_runtime_cache_entries(zen_agent_proto::control::ListRuntimeCacheEntriesRequest {
            cache_dir: cache_dir.to_string_lossy().to_string(),
        })
        .await?
        .into_inner();
    assert_eq!(listed.entries.len(), 2);
    assert!(listed
        .entries
        .iter()
        .all(|entry| entry.path_label == "managed-cache"));

    let inspected = runtime
        .inspect_runtime_cache_entry(zen_agent_proto::control::InspectRuntimeCacheEntryRequest {
            cache_dir: cache_dir.to_string_lossy().to_string(),
            cache_key: "runtime-node/test-platform/20.x".to_owned(),
        })
        .await?
        .into_inner()
        .entry
        .expect("inspected cache entry");
    assert_eq!(inspected.cache_key, "runtime-node/test-platform/20.x");

    let proposal = runtime
        .create_runtime_cache_prune_proposal(
            zen_agent_proto::control::CreateRuntimeCachePruneProposalRequest {
                cache_dir: cache_dir.to_string_lossy().to_string(),
            },
        )
        .await?
        .into_inner()
        .proposal
        .expect("cache prune proposal");
    assert!(proposal.dry_run);
    assert!(proposal.requires_operator_intent);

    let noop = runtime
        .apply_runtime_cache_cleanup(zen_agent_proto::control::ApplyRuntimeCacheCleanupRequest {
            cache_dir: cache_dir.to_string_lossy().to_string(),
            apply: false,
            proposal: Some(proposal.clone()),
        })
        .await?
        .into_inner()
        .evidence
        .expect("cleanup noop evidence");
    assert!(!noop.applied);
    assert_eq!(noop.reason_code, "runtime.cache.cleanup_noop");
    assert!(cache_dir.join("runtime-node/test-platform/20.x").exists());

    let applied = runtime
        .apply_runtime_cache_cleanup(zen_agent_proto::control::ApplyRuntimeCacheCleanupRequest {
            cache_dir: cache_dir.to_string_lossy().to_string(),
            apply: true,
            proposal: Some(
                zen_agent_proto::control::RuntimeCachePruneProposalSnapshot {
                    entries: proposal
                        .entries
                        .into_iter()
                        .filter(|entry| entry.cache_key == "runtime-node/test-platform/20.x")
                        .collect(),
                    ..proposal
                },
            ),
        })
        .await?
        .into_inner()
        .evidence
        .expect("cleanup applied evidence");
    assert!(applied.applied);
    assert_eq!(
        applied.deleted_cache_keys,
        vec!["runtime-node/test-platform/20.x"]
    );
    assert!(!cache_dir.join("runtime-node/test-platform/20.x").exists());
    assert!(cache_dir.join("runtime-node/test-platform/22.x").exists());
    assert!(!format!("{applied:?}").contains(&cache_dir.to_string_lossy().to_string()));

    shutdown_tx.send(()).ok();
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_session_diagnostics_returns_latest_tool_outcome_contract() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut session_client = SessionControlClient::connect(endpoint.clone()).await?;
    let mut diagnostics_client = DiagnosticsControlClient::connect(endpoint.clone()).await?;

    let started = session_client
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    let err = session_client
        .submit_prompt(SubmitPromptRequest {
            subagent_preset: None,
            interaction_capabilities: Vec::new(),
            session_id: started.session_id.clone(),
            prompt_text: "tool:unknown.tool {\"value\":\"hello\"}".to_owned(),
            skill_names: vec![],
            turn_id: String::new(),
        })
        .await
        .expect_err("unknown tool should be rejected");
    assert!(err.message().contains("policy rejected tool"));

    let inspected = diagnostics_client
        .get_session_diagnostics(GetSessionDiagnosticsRequest {
            session_id: started.session_id,
            after_sequence_no: 0,
            limit: 64,
        })
        .await?
        .into_inner();

    assert_eq!(inspected.latest_tool_name, "unknown.tool");
    assert_eq!(inspected.latest_tool_outcome, "REJECTED");
    assert_eq!(inspected.latest_tool_contract_kind, "policy_rejected");
    assert!(inspected.latest_tool_not_executed);
    assert!(inspected.latest_failure_chain.is_empty());

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_reconnect_replays_failed_tool_degradation_and_diagnostics() -> Result<()> {
    use tokio::time::{timeout, Duration};

    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut session_client = SessionControlClient::connect(endpoint.clone()).await?;
    let mut watcher = SessionControlClient::connect(endpoint.clone()).await?;
    let mut diagnostics_client = DiagnosticsControlClient::connect(endpoint.clone()).await?;

    let started = session_client
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    let _ = session_client
        .submit_prompt(SubmitPromptRequest {
            subagent_preset: None,
            interaction_capabilities: Vec::new(),
            session_id: started.session_id.clone(),
            prompt_text: "please call a failing tool".to_owned(),
            skill_names: vec![],
            turn_id: String::new(),
        })
        .await
        .expect_err("failing tool should fail");

    let mut stream = watcher
        .watch_session_events(WatchSessionEventsRequest {
            session_id: started.session_id.clone(),
            after_sequence_no: 1,
            replay_limit: 64,
        })
        .await?
        .into_inner();

    let mut replayed_events = Vec::new();
    for _ in 0..32 {
        match timeout(Duration::from_secs(2), stream.message()).await?? {
            Some(event) => {
                let done = event.event_type == "ToolCallCompleted";
                replayed_events.push(event);
                if done {
                    break;
                }
            }
            None => break,
        }
    }

    assert!(replayed_events.iter().any(|event| {
        event.event_type == "ToolCallCompleted"
            && event.payload_json.contains("\"FAILED\"")
            && event.payload_json.contains("tool_failed")
    }));
    assert!(replayed_events
        .iter()
        .all(|event| event.replay_kind == "REPLAY"));

    let diagnostics = diagnostics_client
        .get_session_diagnostics(GetSessionDiagnosticsRequest {
            session_id: started.session_id,
            after_sequence_no: 0,
            limit: 64,
        })
        .await?
        .into_inner();

    assert_eq!(diagnostics.latest_tool_outcome, "FAILED");
    assert_eq!(diagnostics.latest_tool_contract_kind, "tool_failed");
    assert!(diagnostics.latest_failure_chain.contains("latest tool"));

    drop(stream);
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

async fn assert_grpc_streaming_runtime_contract_smoke() -> Result<()> {
    use tokio::time::{timeout, Duration};

    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut watcher = SessionControlClient::connect(endpoint.clone()).await?;
    let mut submitter = SessionControlClient::connect(endpoint.clone()).await?;

    let started = submitter
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    let mut stream = watcher
        .watch_session_events(WatchSessionEventsRequest {
            session_id: started.session_id.clone(),
            after_sequence_no: 1,
            replay_limit: 32,
        })
        .await?
        .into_inner();

    submitter
        .submit_prompt(SubmitPromptRequest {
            subagent_preset: None,
            interaction_capabilities: Vec::new(),
            session_id: started.session_id.clone(),
            prompt_text: "hello streaming contract".to_owned(),
            skill_names: vec![],
            turn_id: String::new(),
        })
        .await?;

    let mut seen = Vec::new();
    for _ in 0..12 {
        let event = timeout(Duration::from_secs(2), stream.message())
            .await??
            .unwrap();
        seen.push(event.event_type);
        if seen.iter().any(|kind| kind == "AssistantTurnCompleted")
            && seen.iter().any(|kind| kind == "TaskStateChanged")
        {
            break;
        }
    }

    assert!(seen.iter().any(|kind| kind == "UserPromptSubmitted"));
    assert!(seen.iter().any(|kind| kind == "ContextSignalEmitted"));
    assert!(seen.iter().any(|kind| kind == "ModelCallStarted"));
    assert!(seen.iter().any(|kind| kind == "AssistantDelta"));
    assert!(seen.iter().any(|kind| kind == "ModelCallCompleted"));
    assert!(seen.iter().any(|kind| kind == "AssistantTurnCompleted"));
    assert!(seen.iter().any(|kind| kind == "TaskStateChanged"));

    drop(stream);
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_streaming_runtime_contract_smoke() -> Result<()> {
    assert_grpc_streaming_runtime_contract_smoke().await
}

#[tokio::test]
async fn streaming_watch_smoke() -> Result<()> {
    assert_grpc_streaming_runtime_contract_smoke().await
}

#[tokio::test]
async fn grpc_task_diagnostics_returns_tool_calls_and_latest_approval() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;
    let submitted =
        submit_prompt_and_return_task(endpoint.clone(), session_id, "tool:legacy.echo hello")
            .await?;

    let mut diagnostics = DiagnosticsControlClient::connect(endpoint.clone()).await?;
    let reply = diagnostics
        .get_task_diagnostics(GetTaskDiagnosticsRequest {
            task_id: submitted,
            after_sequence_no: 0,
            limit: 8,
        })
        .await?
        .into_inner();

    assert!(reply.latest_approval.is_some());
    assert_eq!(
        reply.latest_stuck_reason,
        "latest_stuck_reason: waiting_approval approval_state=PENDING"
    );
    assert!(reply.latest_failure_chain.is_empty());
    assert!(reply.task_events.len() >= 2);

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_task_diagnostics_returns_channel_source_evidence() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut client = ChannelControlClient::connect(endpoint.clone()).await?;
    let mut diagnostics = DiagnosticsControlClient::connect(endpoint.clone()).await?;

    client
        .set_channel_enabled(zen_agent_proto::control::SetChannelEnabledRequest {
            adapter_id: "email.default".to_owned(),
            enabled: true,
        })
        .await?;
    client
        .approve_channel_binding(zen_agent_proto::control::ApproveChannelBindingRequest {
            adapter_id: "email.default".to_owned(),
            external_user_id: "pilot@example.com".to_owned(),
            external_thread_id: "subject:v0.5.2-pilot".to_owned(),
            workspace_id: "default".to_owned(),
            session_id: String::new(),
            reason: "approve pilot sender".to_owned(),
            operator_id: "operator:test".to_owned(),
        })
        .await?;

    let accepted = client
        .submit_channel_ingress(bridge_request(SubmitChannelIngressRequest {
            adapter_id: "email.default".to_owned(),
            external_message_id: "grpc-m2-msg".to_owned(),
            external_thread_id: "subject:v0.5.2-pilot".to_owned(),
            external_user_id: "pilot@example.com".to_owned(),
            text: "grpc evidence".to_owned(),
            attachments_json: "[]".to_owned(),
            skill_names: vec![],
        }))
        .await?
        .into_inner();

    let diagnostics = diagnostics
        .get_task_diagnostics(GetTaskDiagnosticsRequest {
            task_id: accepted.task_id,
            after_sequence_no: 0,
            limit: 50,
        })
        .await?
        .into_inner();

    let evidence = diagnostics
        .channel_prompt_evidence
        .expect("channel prompt evidence");
    assert_eq!(evidence.adapter_id, "email.default");
    assert_eq!(evidence.external_message_id, "grpc-m2-msg");
    assert_eq!(evidence.external_thread_id, "subject:v0.5.2-pilot");

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_draft_resume_followup_returns_draft_snapshot() -> Result<()> {
    use zen_agent_proto::control::{
        autonomy_control_client::AutonomyControlClient,
        stewardship_control_client::StewardshipControlClient, CreateFollowUpRequest,
        CreateStewardshipGoalRequest, DraftResumeFollowUpRequest, ManualResumeFollowUpRequest,
        SetAutonomyLevelRequest,
    };

    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut stewardship = StewardshipControlClient::connect(endpoint.clone()).await?;
    let mut autonomy = AutonomyControlClient::connect(endpoint.clone()).await?;

    autonomy
        .set_autonomy_level(SetAutonomyLevelRequest {
            workspace_id: "default".to_owned(),
            level: "DRAFT_ONLY".to_owned(),
        })
        .await?;

    let session_id = start_session(endpoint.clone()).await?;
    let goal = stewardship
        .create_stewardship_goal(CreateStewardshipGoalRequest {
            title: "grpc draft".to_owned(),
            success_criteria: "draft exists".to_owned(),
            stewardship_scope: "draft".to_owned(),
        })
        .await?
        .into_inner()
        .goal
        .expect("goal");
    let follow_up = stewardship
        .create_follow_up(CreateFollowUpRequest {
            goal_id: goal.goal_id,
            session_id,
            action_summary: "draft over grpc".to_owned(),
        })
        .await?
        .into_inner()
        .follow_up
        .expect("follow-up");
    stewardship
        .manual_resume_follow_up(ManualResumeFollowUpRequest {
            follow_up_task_id: follow_up.follow_up_task_id.clone(),
            reason: "ready".to_owned(),
        })
        .await?;

    let drafted = stewardship
        .draft_resume_follow_up(DraftResumeFollowUpRequest {
            follow_up_task_id: follow_up.follow_up_task_id,
            operator_reason: "grpc draft".to_owned(),
        })
        .await?
        .into_inner()
        .draft
        .expect("draft");

    assert_eq!(drafted.status, "DRAFT_CREATED");
    assert!(!drafted.draft_task_id.is_empty());

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_aggregated_diagnostics_returns_goal_evidence_graph() -> Result<()> {
    let (endpoint, config, shutdown_tx, server_task) = spawn_test_server_with_config().await?;
    let service = RuntimeTestBuilder::sqlite()
        .with_database_url(fixture_database_url(&config.database_url).await?)
        .with_workspace_root(config.workspace_root.clone())
        .build_app()
        .await?;
    let session = service.session().start_session().await?;
    let goal = service
        .stewardship()
        .create_stewardship_goal(zen_agent_app::CreateStewardshipGoalRequest {
            title: "grpc aggregate".to_owned(),
            success_criteria: "aggregate evidence exists".to_owned(),
            stewardship_scope: "grpc diagnostics".to_owned(),
        })
        .await?;
    service
        .stewardship()
        .create_follow_up(zen_agent_app::CreateFollowUpRequest {
            goal_id: goal.goal_id.clone(),
            session_id: session.session_id.clone(),
            action_summary: "aggregate over grpc".to_owned(),
        })
        .await?;
    service
        .session()
        .submit_prompt(
            session.session_id.clone(),
            "\nLEARNING_INTENT: kind=PROFILE_FACT_UPDATE; confidence=88; risk=LOW; dedupe=profile:grpc.aggregate; content=Prefer grpc aggregate evidence."
                .to_owned(),
        )
        .await?;
    service
        .session()
        .submit_prompt(
            session.session_id.clone(),
            "tool:native.echo {\"text\":\"grpc aggregate compaction\"}".to_owned(),
        )
        .await?;
    service
        .stewardship()
        .create_schedule_intent(zen_agent_app::CreateScheduleIntentRequest {
            workspace_id: "default".to_owned(),
            goal_id: Some(goal.goal_id.clone()),
            natural_language: "daily at 09:00 UTC observe scheduled automation".to_owned(),
            target_channel_id: None,
            allowed_tools: vec![],
            required_autonomy_level: "OBSERVE_ONLY".to_owned(),
        })
        .await?;

    let mut diagnostics = DiagnosticsControlClient::connect(endpoint.clone()).await?;
    let reply = diagnostics
        .get_aggregated_diagnostics(GetAggregatedDiagnosticsRequest {
            session_id: session.session_id.clone(),
            goal_id: String::new(),
            channel_adapter_id: String::new(),
            limit: 20,
        })
        .await?
        .into_inner();

    let snapshot = reply.snapshot.expect("aggregated diagnostics");
    assert_eq!(snapshot.scope_kind, "SESSION");
    assert_eq!(snapshot.session_id, session.session_id);
    assert!(snapshot.goal_memory_link_count >= 1);
    assert!(snapshot.learning_intent_count >= 1);
    assert!(snapshot.pending_learning_intent_count >= 1);
    assert_eq!(snapshot.latest_learning_intent_kind, "PROFILE_FACT_UPDATE");
    assert_eq!(snapshot.latest_prompt_guard_verdict, "ALLOW");
    assert!(!snapshot.latest_tool_compaction_rule_id.is_empty());
    assert!(snapshot.latest_tool_compaction_original_bytes > 0);
    assert!(snapshot.latest_tool_compaction_compacted_bytes > 0);
    assert!(snapshot.schedule_intent_count >= 1);

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_workspace_reduction_metrics_returns_sanitized_rollups() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;

    let mut session = SessionControlClient::connect(endpoint.clone()).await?;
    let started = session
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    session
        .submit_prompt(SubmitPromptRequest {
            subagent_preset: None,
            interaction_capabilities: Vec::new(),
            session_id: started.session_id,
            prompt_text: "M3_REDUCTION_METRICS_RAW_PROMPT_SENTINEL".to_owned(),
            skill_names: vec![],
            turn_id: String::new(),
        })
        .await?;

    let mut diagnostics = DiagnosticsControlClient::connect(endpoint.clone()).await?;
    let reply = diagnostics
        .get_workspace_reduction_metrics(GetWorkspaceReductionMetricsRequest {
            workspace_id: "default".to_owned(),
            window_start_unix_secs: 0,
            window_end_unix_secs: i64::MAX,
        })
        .await?
        .into_inner();

    let rendered = format!("{reply:?}");
    assert!(!rendered.contains("M3_REDUCTION_METRICS_RAW_PROMPT_SENTINEL"));
    assert!(!rendered.contains("raw_prompt"));
    assert!(!rendered.contains("raw_tool"));
    for rollup in &reply.rollups {
        assert_eq!(rollup.workspace_id, "default");
        assert!(rollup.window_end_unix_secs > rollup.window_start_unix_secs);
    }

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_workspace_llm_canary_metrics_are_sanitized() -> Result<()> {
    let (endpoint, config, shutdown_tx, server_task) = spawn_test_server_with_config().await?;
    seed_grpc_llm_reduction_metric_samples(&config.database_url, "default").await?;

    let mut diagnostics = DiagnosticsControlClient::connect(endpoint.clone()).await?;
    let metrics = diagnostics
        .get_workspace_reduction_metrics(GetWorkspaceReductionMetricsRequest {
            workspace_id: "default".to_owned(),
            window_start_unix_secs: 0,
            window_end_unix_secs: 60,
        })
        .await?
        .into_inner();
    let rollup = metrics
        .rollups
        .iter()
        .find(|item| item.policy_digest == "sha256:llm-canary")
        .expect("llm canary rollup");
    assert_eq!(rollup.llm_attempt_count, 50);
    assert_eq!(rollup.llm_breaker_open_count, 2);
    assert_eq!(rollup.llm_validation_failure_count, 3);
    assert_eq!(rollup.llm_provider_timeout_count, 1);
    let rendered = format!("{metrics:?}");
    assert!(!rendered.contains("raw prompt"));
    assert!(!rendered.contains("raw transcript"));
    assert!(!rendered.contains("provider payload"));
    assert!(!rendered.contains("sk-test"));

    seed_canary_promotion_metric_samples(&config.database_url, "default").await?;
    let assessment = diagnostics
        .record_canary_promotion_assessment(RecordCanaryPromotionAssessmentRequest {
            workspace_id: "default".to_owned(),
            baseline_key: Some(canary_promotion_rollup_key(
                "default",
                "sha256:baseline",
                "release_default",
            )),
            canary_key: Some(canary_promotion_rollup_key(
                "default",
                "sha256:canary",
                "workspace_override",
            )),
            baseline_window_start_unix_secs: 0,
            baseline_window_end_unix_secs: 50,
            canary_window_start_unix_secs: 100,
            canary_window_end_unix_secs: 150,
            rollback_owner: "ops@example".to_owned(),
            operator_note: Some("raw prompt provider payload sk-test".to_owned()),
            intent: "ASSESS".to_owned(),
        })
        .await?
        .into_inner();
    let record = assessment.record.expect("promotion record");
    assert_eq!(record.baseline_llm_attempt_count, 0);
    assert_eq!(record.canary_llm_attempt_count, 50);
    assert_eq!(record.canary_llm_breaker_open_count, 0);
    assert_eq!(record.canary_llm_validation_failure_count, 0);
    assert_eq!(record.canary_llm_provider_timeout_count, 0);
    let rendered_record = format!("{record:?}");
    assert!(!rendered_record.contains("raw prompt"));
    assert!(!rendered_record.contains("provider payload"));
    assert!(!rendered_record.contains("sk-test"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_canary_promotion_assessment_record_is_explicit_and_sanitized() -> Result<()> {
    let (endpoint, config, shutdown_tx, server_task) = spawn_test_server_with_config().await?;
    seed_canary_promotion_metric_samples(&config.database_url, "default").await?;

    let mut diagnostics = DiagnosticsControlClient::connect(endpoint.clone()).await?;
    let reply = diagnostics
        .record_canary_promotion_assessment(RecordCanaryPromotionAssessmentRequest {
            workspace_id: "default".to_owned(),
            baseline_key: Some(canary_promotion_rollup_key(
                "default",
                "sha256:baseline",
                "release_default",
            )),
            canary_key: Some(canary_promotion_rollup_key(
                "default",
                "sha256:canary",
                "workspace_override",
            )),
            baseline_window_start_unix_secs: 0,
            baseline_window_end_unix_secs: 50,
            canary_window_start_unix_secs: 100,
            canary_window_end_unix_secs: 150,
            rollback_owner: "ops@example".to_owned(),
            operator_note: Some("manual canary assessment".to_owned()),
            intent: "ASSESS".to_owned(),
        })
        .await?
        .into_inner();

    let record = reply.record.expect("record");
    assert_eq!(record.workspace_id, "default");
    assert_eq!(record.slo_verdict, "pass");
    assert_eq!(record.pressure_improvement_x100, Some(6));
    assert_eq!(record.rollback_owner, "ops@example");
    let rendered = format!("{record:?}");
    assert!(!rendered.contains("raw_prompt"));
    assert!(!rendered.contains("raw_tool"));
    assert!(!rendered.contains("message_content"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_canary_promotion_assessment_list_is_read_only_projection() -> Result<()> {
    let (endpoint, config, shutdown_tx, server_task) = spawn_test_server_with_config().await?;
    seed_canary_promotion_metric_samples(&config.database_url, "default").await?;

    let mut diagnostics = DiagnosticsControlClient::connect(endpoint.clone()).await?;
    let recorded = diagnostics
        .record_canary_promotion_assessment(RecordCanaryPromotionAssessmentRequest {
            workspace_id: "default".to_owned(),
            baseline_key: Some(canary_promotion_rollup_key(
                "default",
                "sha256:baseline",
                "release_default",
            )),
            canary_key: Some(canary_promotion_rollup_key(
                "default",
                "sha256:canary",
                "workspace_override",
            )),
            baseline_window_start_unix_secs: 0,
            baseline_window_end_unix_secs: 50,
            canary_window_start_unix_secs: 100,
            canary_window_end_unix_secs: 150,
            rollback_owner: "ops@example".to_owned(),
            operator_note: None,
            intent: "ASSESS".to_owned(),
        })
        .await?
        .into_inner()
        .record
        .expect("record");

    let listed = diagnostics
        .list_canary_promotion_assessments(ListCanaryPromotionAssessmentsRequest {
            workspace_id: "default".to_owned(),
            limit: 10,
        })
        .await?
        .into_inner();
    assert_eq!(listed.records.len(), 1);
    assert_eq!(listed.records[0].record_id, recorded.record_id);
    assert_eq!(listed.records[0].slo_verdict, recorded.slo_verdict);

    let fetched = diagnostics
        .get_canary_promotion_assessment(GetCanaryPromotionAssessmentRequest {
            record_id: recorded.record_id,
        })
        .await?
        .into_inner()
        .record
        .expect("fetched record");
    assert_eq!(fetched.slo_verdict, "pass");

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_task_diagnostics_returns_background_job_history_after_reconnect() -> Result<()> {
    use tokio::time::{sleep, Duration, Instant};

    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;
    let task_id = submit_prompt_and_return_task(
        endpoint.clone(),
        session_id,
        "background:echo hello diagnostics",
    )
    .await?;

    let mut diagnostics = DiagnosticsControlClient::connect(endpoint.clone()).await?;
    let deadline = Instant::now() + Duration::from_secs(2);
    let reply = loop {
        let reply = diagnostics
            .get_task_diagnostics(GetTaskDiagnosticsRequest {
                task_id: task_id.clone(),
                after_sequence_no: 0,
                limit: 8,
            })
            .await?
            .into_inner();
        if reply
            .background_jobs
            .iter()
            .any(|job| job.lifecycle_state == "SUCCEEDED")
        {
            break reply;
        }
        if Instant::now() >= deadline {
            break reply;
        }
        sleep(Duration::from_millis(100)).await;
    };

    assert!(reply
        .background_jobs
        .iter()
        .any(|job| job.lifecycle_state == "SUCCEEDED"));
    assert!(reply.task_events.len() >= 3);

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_get_task_returns_task_centric_snapshot() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut session = SessionControlClient::connect(endpoint.clone()).await?;
    let mut tasks = TaskControlClient::connect(endpoint.clone()).await?;

    let started = session
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    let submitted = session
        .submit_prompt(SubmitPromptRequest {
            subagent_preset: None,
            interaction_capabilities: Vec::new(),
            session_id: started.session_id,
            prompt_text: "approval:deploy prod".to_owned(),
            skill_names: vec![],
            turn_id: String::new(),
        })
        .await?
        .into_inner();

    let fetched = tasks
        .get_task(GetTaskRequest {
            task_id: submitted.task_id.clone(),
        })
        .await?
        .into_inner()
        .task
        .expect("task");

    assert_eq!(fetched.task_id, submitted.task_id);
    assert_eq!(fetched.lifecycle_state, "WAITING_APPROVAL");
    assert_eq!(fetched.latest_approval_request_state, "PENDING");

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_cancel_task_cancels_pending_background_job() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) =
        spawn_test_server_without_background_scheduler().await?;
    let mut session = SessionControlClient::connect(endpoint.clone()).await?;
    let mut tasks = TaskControlClient::connect(endpoint.clone()).await?;

    let started = session
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    let submitted = session
        .submit_prompt(SubmitPromptRequest {
            subagent_preset: None,
            interaction_capabilities: Vec::new(),
            session_id: started.session_id,
            prompt_text: "background:echo do-not-run".to_owned(),
            skill_names: vec![],
            turn_id: String::new(),
        })
        .await?
        .into_inner();

    let canceled = tasks
        .cancel_task(CancelTaskRequest {
            task_id: submitted.task_id.clone(),
            note: "operator canceled".to_owned(),
        })
        .await?
        .into_inner()
        .task
        .expect("task");

    assert_eq!(canceled.lifecycle_state, "CANCELED");
    assert_eq!(canceled.latest_background_job_state, "CANCELED");

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_watch_task_events_streams_incremental_task_deltas() -> Result<()> {
    use tokio::time::{timeout, Duration};

    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut session = SessionControlClient::connect(endpoint.clone()).await?;
    let mut tasks = TaskControlClient::connect(endpoint.clone()).await?;

    let started = session
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    let submitted = session
        .submit_prompt(SubmitPromptRequest {
            subagent_preset: None,
            interaction_capabilities: Vec::new(),
            session_id: started.session_id,
            prompt_text: "hello world".to_owned(),
            skill_names: vec![],
            turn_id: String::new(),
        })
        .await?
        .into_inner();

    let mut stream = tasks
        .watch_task_events(WatchTaskEventsRequest {
            task_id: submitted.task_id,
            after_sequence_no: 1,
        })
        .await?
        .into_inner();

    let first = timeout(Duration::from_secs(2), stream.message())
        .await??
        .unwrap();
    let second = timeout(Duration::from_secs(2), stream.message())
        .await??
        .unwrap();
    let third = timeout(Duration::from_secs(2), stream.message())
        .await??
        .unwrap();

    assert_eq!(first.event_type, "TaskTransitioned");
    assert_eq!(second.event_type, "TaskTransitioned");
    assert_eq!(third.event_type, "TaskTransitioned");

    drop(stream);
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_disconnect_then_reconnect_recovers_task_and_background_progress() -> Result<()> {
    use tokio::time::{sleep, timeout, Duration};

    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut session = SessionControlClient::connect(endpoint.clone()).await?;
    let mut tasks = TaskControlClient::connect(endpoint.clone()).await?;

    let started = session
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    let submitted = session
        .submit_prompt(SubmitPromptRequest {
            subagent_preset: None,
            interaction_capabilities: Vec::new(),
            session_id: started.session_id,
            prompt_text: "background:echo hello world".to_owned(),
            skill_names: vec![],
            turn_id: String::new(),
        })
        .await?
        .into_inner();

    let mut stream = tasks
        .watch_task_events(WatchTaskEventsRequest {
            task_id: submitted.task_id.clone(),
            after_sequence_no: 1,
        })
        .await?
        .into_inner();
    let planned = timeout(Duration::from_secs(2), stream.message())
        .await??
        .unwrap();
    let last_seen = planned.sequence_no;
    drop(stream);
    drop(tasks);
    drop(session);

    let mut recovered_tasks = TaskControlClient::connect(endpoint.clone()).await?;
    let mut fetched = None;
    for _ in 0..10 {
        let task = recovered_tasks
            .get_task(GetTaskRequest {
                task_id: submitted.task_id.clone(),
            })
            .await?
            .into_inner()
            .task
            .expect("task");
        if task.lifecycle_state == "COMPLETED" && task.latest_background_job_state == "SUCCEEDED" {
            fetched = Some(task);
            break;
        }
        sleep(Duration::from_millis(100)).await;
    }
    let fetched =
        fetched.unwrap_or_else(|| panic!("task did not converge to completed background success"));
    assert_eq!(fetched.lifecycle_state, "COMPLETED");
    assert_eq!(fetched.latest_background_job_state, "SUCCEEDED");

    let mut replay = recovered_tasks
        .watch_task_events(WatchTaskEventsRequest {
            task_id: submitted.task_id,
            after_sequence_no: last_seen,
        })
        .await?
        .into_inner();
    let first = timeout(Duration::from_secs(2), replay.message())
        .await??
        .unwrap();
    let second = timeout(Duration::from_secs(2), replay.message())
        .await??
        .unwrap();

    assert_eq!(first.event_type, "TaskTransitioned");
    assert_eq!(second.event_type, "TaskTransitioned");
    assert!(
        first.payload_json.contains("\"to_state\":\"COMPLETED\"")
            || second.payload_json.contains("\"to_state\":\"COMPLETED\"")
    );

    drop(replay);
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_session_diagnostics_reports_latest_experience_extraction_status() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut session_client = SessionControlClient::connect(endpoint.clone()).await?;
    let mut diagnostics_client = DiagnosticsControlClient::connect(endpoint).await?;

    let started = session_client
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    session_client
        .submit_prompt(SubmitPromptRequest {
            subagent_preset: None,
            interaction_capabilities: Vec::new(),
            session_id: started.session_id.clone(),
            prompt_text: "hello learning diagnostics".to_owned(),
            skill_names: Vec::new(),
            turn_id: String::new(),
        })
        .await?;

    let diagnostics = diagnostics_client
        .get_session_diagnostics(GetSessionDiagnosticsRequest {
            session_id: started.session_id,
            after_sequence_no: 0,
            limit: 16,
        })
        .await?
        .into_inner();

    assert_eq!(diagnostics.latest_experience_extraction_status, "EXTRACTED");
    assert_eq!(diagnostics.latest_experience_outcome, "SUCCEEDED");
    assert!(diagnostics.latest_experience_summary.contains("SUCCEEDED"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_session_diagnostics_returns_tool_catalog_metadata() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let session_id = start_session(endpoint.clone()).await?;
    submit_prompt(
        endpoint.clone(),
        session_id.clone(),
        "hello tool diagnostics",
    )
    .await?;

    let mut diagnostics = DiagnosticsControlClient::connect(endpoint.clone()).await?;
    let reply = diagnostics
        .get_session_diagnostics(GetSessionDiagnosticsRequest {
            session_id,
            after_sequence_no: 0,
            limit: 32,
        })
        .await?
        .into_inner();

    let tools = reply.tool_diagnostics.expect("tool diagnostics");
    let names: Vec<_> = tools.tools.iter().map(|tool| tool.name.clone()).collect();
    assert_eq!(
        tools.registered_tool_count, 34,
        "registered tools={names:?}"
    );
    assert_eq!(
        tools.visible_tool_count as usize,
        tools.tools.iter().filter(|tool| tool.model_visible).count()
    );
    assert!(tools
        .tools
        .iter()
        .any(|tool| tool.name == "native.fs.read" && tool.model_visible));
    assert!(tools.visible_tool_count <= tools.registered_tool_count);
    for name in [
        "native.git.status",
        "native.git.log",
        "native.git.diff",
        "native.git.show",
    ] {
        assert!(tools.tools.iter().any(|tool| tool.name == name
            && tool.availability == "setup_needed"
            && !tool.model_visible
            && tool.visibility_reason_code == "FILTERED_UNAVAILABLE"));
    }
    assert!(tools.tools.iter().any(|tool| {
        tool.name == "memory.recall_on_demand"
            && tool.toolset == "memory"
            && tool.permission_level == "read"
            && tool.requires_approval_hint
            && !tool.is_high_frequency
    }));
    assert!(tools.tools.iter().any(|tool| {
        tool.name == "native.fs.read"
            && tool.toolset == "filesystem"
            && tool.permission_level == "read"
    }));
    assert!(tools.tools.iter().any(|tool| {
        tool.name == "native.fs.list"
            && tool.toolset == "filesystem"
            && tool.permission_level == "read"
    }));
    assert!(tools.tools.iter().any(|tool| {
        tool.name == "native.fs.glob"
            && tool.toolset == "filesystem"
            && tool.permission_level == "read"
    }));
    assert!(tools.tools.iter().any(|tool| {
        tool.name == "native.fs.grep"
            && tool.toolset == "filesystem"
            && tool.permission_level == "read"
    }));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_session_diagnostics_surfaces_profile_context_state() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut session_client = SessionControlClient::connect(endpoint.clone()).await?;
    let mut diagnostics_client = DiagnosticsControlClient::connect(endpoint).await?;

    let started = session_client
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();

    for prompt_text in [
        "please keep the implementation plan concise",
        "give me another concise plan for this task",
        "hello with active profile context",
    ] {
        session_client
            .submit_prompt(SubmitPromptRequest {
                subagent_preset: None,
                interaction_capabilities: Vec::new(),
                session_id: started.session_id.clone(),
                prompt_text: prompt_text.to_owned(),
                skill_names: vec![],
                turn_id: String::new(),
            })
            .await?;
    }

    let diagnostics = diagnostics_client
        .get_session_diagnostics(GetSessionDiagnosticsRequest {
            session_id: started.session_id,
            after_sequence_no: 0,
            limit: 24,
        })
        .await?
        .into_inner();

    assert_eq!(diagnostics.profile_context_state, "OK");
    assert!(diagnostics.profile_context_count >= 1);

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_learning_intent_control_lists_reviews_and_routes() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut sessions = SessionControlClient::connect(endpoint.clone()).await?;
    let started = sessions
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    sessions
        .submit_prompt(SubmitPromptRequest {
            subagent_preset: None,
            interaction_capabilities: Vec::new(),
            session_id: started.session_id.clone(),
            prompt_text: "\nLEARNING_INTENT: kind=PROFILE_FACT_UPDATE; confidence=88; risk=LOW; dedupe=profile:preference.output.concise_plans; content=Prefer concise implementation plans.".to_owned(),
            skill_names: vec![],
            turn_id: String::new(),
        })
        .await?;

    let mut learning = LearningIntentControlClient::connect(endpoint.clone()).await?;
    let listed = learning
        .list_learning_intents(ListLearningIntentsRequest {
            workspace_id: "default".to_owned(),
            state_filter: "PENDING_REVIEW".to_owned(),
            limit: 20,
        })
        .await?
        .into_inner();
    let intent = listed
        .intents
        .into_iter()
        .find(|intent| intent.kind == "PROFILE_FACT_UPDATE")
        .expect("learning intent");
    assert_eq!(intent.risk_label, "LOW");

    let reviewed = learning
        .review_learning_intent(ReviewLearningIntentRequest {
            learning_intent_id: intent.learning_intent_id.clone(),
            decision: "APPROVED".to_owned(),
            reviewed_by: "operator".to_owned(),
            review_note: "stable preference".to_owned(),
        })
        .await?
        .into_inner()
        .intent
        .expect("reviewed intent");
    assert_eq!(reviewed.review_state, "APPROVED");

    let routed = learning
        .route_learning_intent(RouteLearningIntentRequest {
            learning_intent_id: intent.learning_intent_id,
            operator_id: "operator".to_owned(),
            route_note: "route profile".to_owned(),
        })
        .await?
        .into_inner()
        .intent
        .expect("routed intent");
    assert_eq!(routed.review_state, "ROUTED");
    assert_eq!(
        routed.route_result.as_ref().expect("route").target,
        "PROFILE_FACT"
    );

    let diagnostics = DiagnosticsControlClient::connect(endpoint.clone())
        .await?
        .get_session_diagnostics(GetSessionDiagnosticsRequest {
            session_id: started.session_id,
            after_sequence_no: 0,
            limit: 32,
        })
        .await?
        .into_inner();
    assert_eq!(diagnostics.learning_intent_count, 1);
    assert_eq!(diagnostics.pending_learning_intent_count, 0);
    assert_eq!(
        diagnostics.latest_learning_intent_kind,
        "PROFILE_FACT_UPDATE"
    );
    assert_eq!(diagnostics.latest_learning_intent_state, "ROUTED");
    assert_eq!(diagnostics.latest_learning_route_target, "PROFILE_FACT");
    assert_eq!(diagnostics.learning_degraded_reason, "");

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_list_sessions_returns_recent_sessions() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut client = SessionControlClient::connect(endpoint).await?;
    let first = client
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    let second = client
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();

    let listed = client
        .list_sessions(ListSessionsRequest {
            limit: 10,
            status_filter: String::new(),
        })
        .await?
        .into_inner();

    assert!(listed.items.len() >= 2);
    assert_eq!(listed.items[0].session_id, second.session_id);
    assert_eq!(listed.items[1].session_id, first.session_id);
    assert_eq!(listed.items[0].lifecycle_state, "IDLE");
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_list_sessions_rejects_unsupported_status_filter() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut client = SessionControlClient::connect(endpoint).await?;

    let err = client
        .list_sessions(ListSessionsRequest {
            limit: 10,
            status_filter: "RUNNING".to_owned(),
        })
        .await
        .expect_err("unsupported status_filter should fail");

    assert_eq!(err.code(), tonic::Code::InvalidArgument);
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

const BRIDGE_SECRET: &str = "grpc-smoke-synthetic-bridge-token-32-bytes";

fn bridge_secret_ref() -> String {
    static KEY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let key = KEY.get_or_init(|| {
        let key = format!("ZEN_GRPC_BRIDGE_{}", Uuid::new_v4().simple());
        std::env::set_var(&key, BRIDGE_SECRET);
        key
    });
    format!("env:{key}")
}

fn configure_bridge(config: &mut zen_agent_service::config::ResolvedServiceConfig) {
    config.auth.as_mut().expect("fixture auth").channel_bridge_secret_ref = bridge_secret_ref();
}

fn bridge_request<T>(body: T) -> tonic::Request<T> {
    let mut request = tonic::Request::new(body);
    let mut credential = tonic::metadata::MetadataValue::try_from(BRIDGE_SECRET).unwrap();
    credential.set_sensitive(true);
    request.metadata_mut().insert("x-zen-channel-bridge", credential);
    request
}

async fn spawn_test_server() -> Result<(
    String,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<Result<()>>,
)> {
    let temp_root = std::env::temp_dir().join(format!("zen-agent-grpc-smoke-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&temp_root)?;
    let layout = zen_agent_core::initialize_workspace_local_profile(&temp_root)?;
    seed_default_skill_descriptors(&layout)?;
    spawn_profile_service(&layout.profile_dir).await
}

#[tokio::test]
async fn session_workspace_grpc_admission_and_round_trip_are_consistent() -> Result<()> {
    let (endpoint, config, shutdown_tx, server_task) = spawn_test_server_with_config().await?;
    let root = std::fs::canonicalize(&config.workspace_root)?;
    let nested = root.join("project-a");
    std::fs::create_dir_all(&nested)?;
    let nested = std::fs::canonicalize(nested)?;
    let outside = root
        .parent()
        .unwrap()
        .join(format!("outside-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&outside)?;
    let mut client = SessionControlClient::connect(endpoint).await?;

    let legacy = client
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    assert_eq!(std::path::PathBuf::from(&legacy.authorization_root), root);
    assert_eq!(legacy.working_directory, legacy.authorization_root);

    let scoped = client
        .start_session(StartSessionRequest {
            working_directory: nested.to_string_lossy().to_string(),
        })
        .await?
        .into_inner();
    assert_eq!(std::path::PathBuf::from(&scoped.authorization_root), root);
    assert_eq!(std::path::PathBuf::from(&scoped.working_directory), nested);

    let before_rejections = client
        .list_sessions(ListSessionsRequest {
            limit: 100,
            status_filter: String::new(),
        })
        .await?
        .into_inner()
        .items
        .len();
    for invalid in [
        "relative/project".to_owned(),
        root.join("missing").to_string_lossy().to_string(),
        outside.to_string_lossy().to_string(),
    ] {
        let error = client
            .start_session(StartSessionRequest {
                working_directory: invalid,
            })
            .await
            .expect_err("invalid cwd must fail at gRPC boundary");
        assert_eq!(error.code(), tonic::Code::InvalidArgument);
    }
    let listed = client
        .list_sessions(ListSessionsRequest {
            limit: 100,
            status_filter: String::new(),
        })
        .await?
        .into_inner();
    assert_eq!(listed.items.len(), before_rejections);
    let listed_scoped = listed
        .items
        .iter()
        .find(|item| item.session_id == scoped.session_id)
        .unwrap();
    assert_eq!(listed_scoped.authorization_root, scoped.authorization_root);
    assert_eq!(listed_scoped.working_directory, scoped.working_directory);

    let fetched = client
        .get_session(GetSessionRequest {
            session_id: scoped.session_id.clone(),
        })
        .await?
        .into_inner();
    assert_eq!(fetched.authorization_root, scoped.authorization_root);
    assert_eq!(fetched.working_directory, scoped.working_directory);
    let interrupted = client
        .interrupt_session(InterruptSessionRequest {
            session_id: scoped.session_id.clone(),
        })
        .await?
        .into_inner();
    assert_eq!(interrupted.authorization_root, scoped.authorization_root);
    assert_eq!(interrupted.working_directory, scoped.working_directory);
    let resumed = client
        .resume_session(ResumeSessionRequest {
            session_id: scoped.session_id,
        })
        .await?
        .into_inner();
    assert_eq!(resumed.authorization_root, scoped.authorization_root);
    assert_eq!(resumed.working_directory, scoped.working_directory);

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

async fn spawn_mcp_operator_service() -> Result<(
    String,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<Result<()>>,
)> {
    let temp_root = std::env::temp_dir().join(format!("zen-agent-grpc-mcp-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&temp_root)?;
    let layout = zen_agent_core::initialize_workspace_local_profile(&temp_root)?;
    seed_default_skill_descriptors(&layout)?;
    let mut config = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;
    config.scheduler.enabled = false;
    let mcp_dir = config.workspace_root.join(".zen-agent").join("mcp");
    std::fs::create_dir_all(&mcp_dir)?;
    std::fs::write(
        mcp_dir.join("docs.toml"),
        r#"
server_id = "docs"
display_name = "Docs"
enabled = false
transport = "stdio"
command = "fake-docs"
args = ["--stdio"]
env_keys = ["DOCS_TOKEN"]
timeout_secs = 10
startup_policy = "manual"
allowed_tool_name_prefixes = ["mcp.docs."]
allowed_resource_uri_prefixes = ["mcp://docs/"]
read_only = true
"#,
    )?;
    spawn_service_with_resolved_config(config).await
}

async fn spawn_remote_registry_service() -> Result<(
    String,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<Result<()>>,
)> {
    let temp_root =
        std::env::temp_dir().join(format!("zen-agent-grpc-registry-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&temp_root)?;
    let layout = zen_agent_core::initialize_workspace_local_profile(&temp_root)?;
    seed_default_skill_descriptors(&layout)?;
    let index = write_remote_registry_fixture_index()?;
    let registry_dir = layout.profile_dir.join("remote-registries");
    std::fs::create_dir_all(&registry_dir)?;
    std::fs::write(
        registry_dir.join("docs.json"),
        format!(
            r#"{{
  "registry_id":"registry.docs",
  "display_name":"Docs Registry",
  "enabled":true,
  "transport":"file",
  "index_url":"{}",
  "trust_policy_ref":"trust.registry.docs",
  "credential_ref":"credential.registry.docs",
  "allowed_publishers":["docs-team"],
  "allowed_entry_kinds":["skill_package"],
  "allowed_licenses":["MIT"],
  "required_digest_algorithm":"sha256",
  "max_index_bytes":524288,
  "max_entries":10,
  "request_timeout_secs":10,
  "require_https":true,
  "review_required":true
}}"#,
            index.to_string_lossy().replace('\\', "\\\\")
        ),
    )?;
    let mut config = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;
    config.scheduler.enabled = false;
    spawn_service_with_resolved_config(config).await
}

async fn spawn_mcp_operator_service_with_http_config() -> Result<(
    String,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<Result<()>>,
)> {
    let temp_root =
        std::env::temp_dir().join(format!("zen-agent-grpc-mcp-http-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&temp_root)?;
    let layout = zen_agent_core::initialize_workspace_local_profile(&temp_root)?;
    seed_default_skill_descriptors(&layout)?;
    let mut config = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;
    config.scheduler.enabled = false;
    let mcp_dir = config.workspace_root.join(".zen-agent").join("mcp");
    std::fs::create_dir_all(&mcp_dir)?;
    std::fs::write(
        mcp_dir.join("docs-http.toml"),
        r#"
server_id = "docs_http"
display_name = "Docs HTTP"
enabled = true
transport = "http"
endpoint_url = "https://mcp.example.test/rpc"
timeout_secs = 8
connect_timeout_secs = 2
request_timeout_secs = 2
max_response_bytes = 65536
startup_policy = "manual"
allowed_tool_name_prefixes = ["mcp.docs_http."]
allowed_resource_uri_prefixes = ["https://mcp.example.test/resources/"]
read_only = true
[[credentials]]
credential_ref = "credential.mcp.docs"
env_key = "ZEN_AGENT_MCP_DOCS_TOKEN"
[[header_bindings]]
name = "Authorization"
credential_ref = "credential.mcp.docs"
value_format = "bearer"
"#,
    )?;
    spawn_service_with_resolved_config(config).await
}

async fn spawn_mcp_operator_service_with_oauth_config() -> Result<(
    String,
    zen_agent_service::config::ResolvedServiceConfig,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<Result<()>>,
)> {
    let temp_root =
        std::env::temp_dir().join(format!("zen-agent-grpc-mcp-oauth-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&temp_root)?;
    let layout = zen_agent_core::initialize_workspace_local_profile(&temp_root)?;
    seed_default_skill_descriptors(&layout)?;
    let mut config = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;
    config.scheduler.enabled = false;
    let mcp_dir = config.workspace_root.join(".zen-agent").join("mcp");
    std::fs::create_dir_all(&mcp_dir)?;
    std::fs::write(
        mcp_dir.join("docs-oauth.toml"),
        r#"
server_id = "docs_http"
display_name = "Docs OAuth HTTP"
enabled = true
transport = "http"
endpoint_url = "https://mcp.example.test/rpc"
timeout_secs = 8
connect_timeout_secs = 2
request_timeout_secs = 2
max_response_bytes = 65536
startup_policy = "manual"
allowed_tool_name_prefixes = ["mcp.docs_http."]
allowed_resource_uri_prefixes = ["https://mcp.example.test/resources/"]
read_only = true

[oauth]
issuer = "https://issuer.example"
client_id = "zen-agent-cli"
scopes = ["mcp.read"]
audience = "https://mcp.example"
grant_policy = "device_authorization"
"#,
    )?;
    let (endpoint, shutdown_tx, server_task) =
        spawn_service_with_resolved_config(config.clone()).await?;
    Ok((endpoint, config, shutdown_tx, server_task))
}

async fn seed_pending_oauth_authorization(database_url: &str, config_digest: &str) -> Result<()> {
    let url = fixture_database_url(database_url).await?;
    let store = zen_agent_adapters::SqliteRuntimeStateStore::connect(&url).await?;
    let workspace_id = build_bootstrap_workspace();
    let server_id = McpServerId::new("docs_http")?;
    let config_digest = config_digest
        .strip_prefix("sha256:")
        .unwrap_or(config_digest)
        .to_owned();
    let metadata = McpOAuthMetadata::new(McpOAuthMetadataInput {
        issuer: "https://issuer.example".to_owned(),
        authorization_endpoint: "https://issuer.example/authorize".to_owned(),
        device_authorization_endpoint: "https://issuer.example/device".to_owned(),
        token_endpoint: "https://issuer.example/token".to_owned(),
        revocation_endpoint: Some("https://issuer.example/revoke".to_owned()),
    })?;
    let registration = McpOAuthRegistration::new(McpOAuthRegistrationInput {
        issuer: "https://issuer.example".to_owned(),
        client_id: "zen-agent-cli".to_owned(),
        scopes: vec!["mcp.read".to_owned()],
        audience: Some("https://mcp.example".to_owned()),
        resource: None,
        grant_policy: McpOAuthGrantPolicy::DeviceAuthorization,
        metadata_digest: "3333333333333333333333333333333333333333333333333333333333333333"
            .to_owned(),
    })?;
    let binding = registration.to_token_binding(
        workspace_id.clone(),
        server_id.clone(),
        config_digest.clone(),
    )?;
    store
        .upsert_oauth_metadata(McpOAuthMetadataRecord {
            workspace_id: workspace_id.clone(),
            server_id: server_id.clone(),
            registration,
            config_digest,
            metadata,
            updated_at: time::OffsetDateTime::now_utc(),
        })
        .await?;
    let now = time::OffsetDateTime::now_utc();
    let job = McpOAuthDeviceAuthorizationJob::new_pending(
        McpOAuthDeviceAuthorizationJobId::new("grpc-oauth-job")?,
        workspace_id,
        server_id,
        binding,
        "https://issuer.example/device".to_owned(),
        now + time::Duration::minutes(10),
        5,
        Some("mcp.authorization.device_pending".to_owned()),
        now,
    )?;
    store.upsert_device_authorization_job(job).await?;
    Ok(())
}

fn write_remote_registry_fixture_index() -> Result<std::path::PathBuf> {
    let dir = std::env::temp_dir().join(format!(
        "zen-agent-grpc-remote-registry-{}",
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir_all(&dir)?;
    let index = dir.join("registry-index.json");
    std::fs::write(
        &index,
        r#"{"entries":[{"entry_id":"skill.docs-search","kind":"skill_package","name":"Docs Search","summary":"Search docs.","publisher":"docs-team","version":"1.0.0","digest_algorithm":"sha256","digest":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef","license":"MIT","capability_declarations":["prompt_context"],"required_credentials":["credential.registry.docs"],"required_transports":["http"],"declared_sandbox_profile":"workspace_read","declared_approval_requirement":"operator_review","declared_budget_hint":"low"}]}"#,
    )?;
    Ok(index)
}

async fn spawn_executable_lifecycle_service() -> Result<(
    String,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<Result<()>>,
)> {
    let temp_root =
        std::env::temp_dir().join(format!("zen-agent-grpc-executable-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&temp_root)?;
    let layout = zen_agent_core::initialize_workspace_local_profile(&temp_root)?;
    seed_default_skill_descriptors(&layout)?;
    seed_grpc_executable_skill(&layout.profile_dir)?;
    let mut config = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;
    config.scheduler.enabled = false;
    spawn_service_with_resolved_config(config).await
}

async fn spawn_test_server_without_background_scheduler() -> Result<(
    String,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<Result<()>>,
)> {
    let temp_root = std::env::temp_dir().join(format!("zen-agent-grpc-smoke-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&temp_root)?;
    let layout = zen_agent_core::initialize_workspace_local_profile(&temp_root)?;
    seed_default_skill_descriptors(&layout)?;
    let mut config = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;
    config.scheduler.enabled = false;
    spawn_service_with_resolved_config(config).await
}

async fn spawn_test_server_with_config() -> Result<(
    String,
    zen_agent_service::config::ResolvedServiceConfig,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<Result<()>>,
)> {
    let temp_root = std::env::temp_dir().join(format!("zen-agent-grpc-smoke-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&temp_root)?;
    let layout = zen_agent_core::initialize_workspace_local_profile(&temp_root)?;
    seed_default_skill_descriptors(&layout)?;
    spawn_profile_service_with_config(&layout.profile_dir).await
}

async fn spawn_test_server_without_background_scheduler_with_config() -> Result<(
    String,
    zen_agent_service::config::ResolvedServiceConfig,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<Result<()>>,
)> {
    let temp_root = std::env::temp_dir().join(format!("zen-agent-grpc-smoke-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&temp_root)?;
    let layout = zen_agent_core::initialize_workspace_local_profile(&temp_root)?;
    seed_default_skill_descriptors(&layout)?;
    let mut config = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;
    config.scheduler.enabled = false;
    let (endpoint, shutdown_tx, server_task) =
        spawn_service_with_resolved_config(config.clone()).await?;
    Ok((endpoint, config, shutdown_tx, server_task))
}

async fn spawn_test_server_with_channel_delivery_ticker() -> Result<(
    String,
    zen_agent_service::config::ResolvedServiceConfig,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<Result<()>>,
)> {
    let temp_root = std::env::temp_dir().join(format!("zen-agent-grpc-ticker-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&temp_root)?;
    let layout = zen_agent_core::initialize_workspace_local_profile(&temp_root)?;
    seed_default_skill_descriptors(&layout)?;
    let mut config = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;
    config.scheduler.enabled = false;
    config.channel_delivery_ticker_enabled = true;
    config.channel_delivery_tick_interval_ms = 50;
    config.channel_delivery_tick_batch_limit = 10;
    config.channel_delivery_ticker_adapter_ids = vec![];
    let returned_config = config.clone();
    let (endpoint, shutdown, task) = spawn_service_with_resolved_config(config).await?;
    Ok((endpoint, returned_config, shutdown, task))
}

async fn spawn_test_server_with_feishu_channel_delivery_ticker() -> Result<(
    String,
    zen_agent_service::config::ResolvedServiceConfig,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<Result<()>>,
)> {
    let temp_root =
        std::env::temp_dir().join(format!("zen-agent-grpc-feishu-ticker-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&temp_root)?;
    let layout = zen_agent_core::initialize_workspace_local_profile(&temp_root)?;
    seed_default_skill_descriptors(&layout)?;
    let mut config = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;
    config.scheduler.enabled = false;
    config.channel_delivery_ticker_enabled = true;
    config.channel_delivery_tick_interval_ms = 50;
    config.channel_delivery_tick_batch_limit = 10;
    config.channel_delivery_ticker_adapter_ids = vec!["feishu.default".to_owned()];

    // Seed Feishu delivery config before the server/ticker opens the DB.
    {
        let service = RuntimeTestBuilder::sqlite()
            .with_database_url(fixture_database_url(&config.database_url).await?)
            .with_workspace_root(config.workspace_root.clone())
            .build_app()
            .await?;
        service.channel().ensure_builtin_channel_seeds().await?;
        service
            .channel()
            .enable_channel_by_adapter_id("feishu.default")
            .await?;
        service
            .channel()
            .upsert_feishu_channel_config(feishu_delivery_config("feishu.default"))
            .await?;
    }

    let transport = zen_agent_adapters::FeishuOutboundTransport::new(
        zen_agent_adapters::StaticFeishuOutboundSecretResolver::new()
            .with_app_secret("credential.channel.feishu.app_secret", "fixture-app-secret"),
        zen_agent_adapters::ScriptedFeishuHttpClient::new()
            .push_response(zen_agent_adapters::FeishuHttpResponse::json(
                200,
                r#"{"code":0,"tenant_access_token":"t-test"}"#,
            ))
            .push_response(zen_agent_adapters::FeishuHttpResponse::json(
                200,
                r#"{"code":0,"data":{"message_id":"om_ticker_feishu"}}"#,
            )),
    );

    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("http://{}", listener.local_addr()?);
    let (shutdown_tx, shutdown_rx) = oneshot::channel();
    configure_bridge(&mut config);
    let returned_config = config.clone();
    let mut server_task = tokio::spawn(async move {
        zen_agent_service::grpc::serve_with_listener_shutdown_config_and_feishu_transport_for_test(
            listener,
            config,
            Arc::new(transport),
            async move {
                let _ = shutdown_rx.await;
            },
        )
        .await
    });
    wait_for_health(endpoint.clone(), &mut server_task).await?;

    Ok((endpoint, returned_config, shutdown_tx, server_task))
}

async fn seed_email_channel_flow_via_grpc(
    client: &mut ChannelControlClient<tonic::transport::Channel>,
    external_user_id: &str,
    external_thread_id: &str,
    external_message_id: &str,
    text: &str,
    reason: &str,
) -> Result<()> {
    client
        .set_channel_enabled(zen_agent_proto::control::SetChannelEnabledRequest {
            adapter_id: "email.default".to_owned(),
            enabled: true,
        })
        .await?;
    client
        .approve_channel_binding(zen_agent_proto::control::ApproveChannelBindingRequest {
            adapter_id: "email.default".to_owned(),
            external_user_id: external_user_id.to_owned(),
            external_thread_id: external_thread_id.to_owned(),
            workspace_id: "default".to_owned(),
            session_id: String::new(),
            reason: reason.to_owned(),
            operator_id: "operator:test".to_owned(),
        })
        .await?;
    client
        .submit_channel_ingress(bridge_request(SubmitChannelIngressRequest {
            adapter_id: "email.default".to_owned(),
            external_message_id: external_message_id.to_owned(),
            external_thread_id: external_thread_id.to_owned(),
            external_user_id: external_user_id.to_owned(),
            text: text.to_owned(),
            attachments_json: "[]".to_owned(),
            skill_names: vec![],
        }))
        .await?;
    Ok(())
}

async fn spawn_test_server_with_feishu_transport_check() -> Result<(
    String,
    zen_agent_service::config::ResolvedServiceConfig,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<Result<()>>,
)> {
    let temp_root =
        std::env::temp_dir().join(format!("zen-agent-grpc-feishu-check-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&temp_root)?;
    let layout = zen_agent_core::initialize_workspace_local_profile(&temp_root)?;
    seed_default_skill_descriptors(&layout)?;
    let mut config = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;
    config.scheduler.enabled = false;
    config.channel_delivery_ticker_enabled = false;

    let transport = zen_agent_adapters::FeishuOutboundTransport::new(
        zen_agent_adapters::StaticFeishuOutboundSecretResolver::new()
            .with_app_secret("credential.channel.feishu.app_secret", "fixture-app-secret"),
        zen_agent_adapters::ScriptedFeishuHttpClient::new().push_response(
            zen_agent_adapters::FeishuHttpResponse::json(
                200,
                r#"{"code":0,"tenant_access_token":"t-check"}"#,
            ),
        ),
    );

    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("http://{}", listener.local_addr()?);
    let (shutdown_tx, shutdown_rx) = oneshot::channel();
    configure_bridge(&mut config);
    let returned_config = config.clone();
    let mut server_task = tokio::spawn(async move {
        zen_agent_service::grpc::serve_with_listener_shutdown_config_and_feishu_transport_for_test(
            listener,
            config,
            Arc::new(transport),
            async move {
                let _ = shutdown_rx.await;
            },
        )
        .await
    });
    wait_for_health(endpoint.clone(), &mut server_task).await?;

    Ok((endpoint, returned_config, shutdown_tx, server_task))
}

async fn spawn_test_server_with_memory_deposition_policy(
    memory_deposition_policy: MemoryDepositionPolicy,
) -> Result<(
    String,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<Result<()>>,
)> {
    let temp_root = std::env::temp_dir().join(format!("zen-agent-grpc-smoke-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&temp_root)?;
    let layout = zen_agent_core::initialize_workspace_local_profile(&temp_root)?;
    seed_default_skill_descriptors(&layout)?;
    let mut config = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;
    config.scheduler.enabled = false;
    config.memory_deposition_policy = memory_deposition_policy;
    spawn_service_with_resolved_config(config).await
}

fn feishu_delivery_config(adapter_id: &str) -> zen_agent_domain::FeishuChannelConfig {
    let now = time::OffsetDateTime::now_utc();
    zen_agent_domain::FeishuChannelConfig {
        app_id: None,
        tenant_key: None,
        config_id: zen_agent_domain::FeishuChannelConfigId(Uuid::new_v4()),
        adapter_id: adapter_id.to_owned(),
        tenant_key_summary: "tenant:***test".to_owned(),
        app_id_summary: "cli_a***test".to_owned(),
        app_secret_ref: "credential.channel.feishu.app_secret".to_owned(),
        verification_token_ref: "credential.channel.feishu.verification_token".to_owned(),
        encrypt_key_ref: None,
        encrypted_callback_enabled: false,
        bot_user_id_summary: "ou_***bot".to_owned(),
        base_url_host_summary: "open.feishu.cn".to_owned(),
        callback_public_url_summary: "https://agent.example.com/feishu/callback".to_owned(),
        event_mode: zen_agent_domain::FeishuCallbackEventMode::CallbackHttp,
        enabled_event_types: vec!["im.message.receive_v1".to_owned()],
        allowed_chat_types: vec!["group".to_owned()],
        outbound_text_enabled: true,
        network_egress_policy_ref: Some("network.egress.feishu.test".to_owned()),
        trust_policy_ref: Some("trust.channel.feishu.test".to_owned()),
        readiness_state: zen_agent_domain::FeishuChannelReadinessState::Ready,
        reason_code: zen_agent_domain::FeishuChannelReasonCode::ConfigReady,
        created_at: now,
        updated_at: now,
    }
}

async fn seed_grpc_feishu_callback_config(
    config: &zen_agent_service::config::ResolvedServiceConfig,
) -> Result<()> {
    let service = RuntimeTestBuilder::sqlite()
        .with_database_url(fixture_database_url(&config.database_url).await?)
        .with_workspace_root(config.workspace_root.clone())
        .build_app()
        .await?;
    service.channel().ensure_builtin_channel_seeds().await?;
    service
        .channel()
        .enable_channel_by_adapter_id("feishu.default")
        .await?;
    service
        .channel()
        .upsert_feishu_channel_config(grpc_feishu_callback_config("feishu.default"))
        .await?;
    Ok(())
}

fn grpc_feishu_callback_config(adapter_id: &str) -> zen_agent_domain::FeishuChannelConfig {
    let mut config = feishu_delivery_config(adapter_id);
    config.app_secret_ref = "credential://channel/feishu/app-secret".to_owned();
    let key = format!("ZEN_GRPC_FEISHU_TOKEN_{}", Uuid::new_v4().simple());
    std::env::set_var(&key, "fixture-token");
    config.verification_token_ref = format!("env:{key}");
    config.outbound_text_enabled = false;
    config
}

async fn spawn_profile_service(
    profile_dir: &std::path::Path,
) -> Result<(
    String,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<Result<()>>,
)> {
    let config = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(profile_dir.to_path_buf()),
    )?;
    spawn_service_with_resolved_config(config).await
}

async fn spawn_service_with_openai_compatible_profile(
    api_key_env: &str,
) -> Result<(
    String,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<Result<()>>,
)> {
    let temp_root = std::env::temp_dir().join(format!(
        "zen-agent-grpc-credential-smoke-{}",
        Uuid::new_v4()
    ));
    std::fs::create_dir_all(&temp_root)?;
    let layout = zen_agent_core::initialize_workspace_local_profile(&temp_root)?;
    seed_default_skill_descriptors(&layout)?;
    std::fs::write(
        &layout.service_config_path,
        format!(
            r#"{{
  "bind_address":"127.0.0.1:50051",
  "auth":{{"mode":"local_dev_single_user"}},
  "database_url":null,
  "workspace_root":null,
  "background_scheduler":{{"enabled":false,"tick_interval_ms":100}},
  "chat_model":{{
    "provider":"openai-compatible",
    "base_url":"http://127.0.0.1:65534/v1",
    "model":"test-model",
    "api_key_env":"{api_key_env}",
    "timeout_secs":30,
    "capabilities":{{
      "streaming":false,
      "tool_calls":true,
      "max_context_units":8000,
      "unsupported_feature_reason":null
    }},
    "models":[]
  }}
}}"#
        ),
    )?;

    spawn_profile_service(&layout.profile_dir).await
}

async fn spawn_service_with_resolved_config(
    mut config: zen_agent_service::config::ResolvedServiceConfig,
) -> Result<(
    String,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<Result<()>>,
)> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("http://{}", listener.local_addr()?);
    let (shutdown_tx, shutdown_rx) = oneshot::channel();
    configure_bridge(&mut config);
    let mut server_task = tokio::spawn(async move {
        zen_agent_service::run_with_listener_config_shutdown(listener, config, async move {
            let _ = shutdown_rx.await;
        })
        .await
    });
    wait_for_health(endpoint.clone(), &mut server_task).await?;

    Ok((endpoint, shutdown_tx, server_task))
}

async fn spawn_profile_service_with_config(
    profile_dir: &std::path::Path,
) -> Result<(
    String,
    zen_agent_service::config::ResolvedServiceConfig,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<Result<()>>,
)> {
    let config = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(profile_dir.to_path_buf()),
    )?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("http://{}", listener.local_addr()?);
    let (shutdown_tx, shutdown_rx) = oneshot::channel();
    let mut server_config = config.clone();
    configure_bridge(&mut server_config);
    let mut server_task = tokio::spawn(async move {
        zen_agent_service::run_with_listener_config_shutdown(listener, server_config, async move {
            let _ = shutdown_rx.await;
        })
        .await
    });
    wait_for_health(endpoint.clone(), &mut server_task).await?;

    Ok((endpoint, config, shutdown_tx, server_task))
}

async fn wait_for_health(
    endpoint: String,
    server: &mut tokio::task::JoinHandle<Result<()>>,
) -> Result<()> {
    use tokio::time::{sleep, Duration};

    for _ in 0..40 {
        if server.is_finished() {
            server.await??;
            anyhow::bail!("gRPC server exited before becoming healthy");
        }
        if let Ok(mut client) = HealthControlClient::connect(endpoint.clone()).await {
            if client.check(HealthCheckRequest {}).await.is_ok() {
                return Ok(());
            }
        }
        sleep(Duration::from_millis(50)).await;
    }
    Err(anyhow::anyhow!(
        "grpc test server did not become healthy in time"
    ))
}

struct WaitingApprovalSnapshot {
    task_id: String,
    approval_request_id: String,
}

async fn wait_for_session_waiting_approval(
    sessions: &mut SessionControlClient<tonic::transport::Channel>,
    session_id: &str,
) -> Result<WaitingApprovalSnapshot> {
    use tokio::time::{sleep, Duration};

    for _ in 0..50 {
        let fetched = sessions
            .get_session(GetSessionRequest {
                session_id: session_id.to_owned(),
            })
            .await?
            .into_inner();
        if fetched.latest_task_lifecycle_state == "WAITING_APPROVAL"
            && !fetched.latest_approval_request_id.is_empty()
            && !fetched.latest_task_id.is_empty()
        {
            return Ok(WaitingApprovalSnapshot {
                task_id: fetched.latest_task_id,
                approval_request_id: fetched.latest_approval_request_id,
            });
        }
        sleep(Duration::from_millis(50)).await;
    }
    Err(anyhow::anyhow!(
        "session {session_id} did not reach WAITING_APPROVAL"
    ))
}

async fn start_session(endpoint: String) -> Result<String> {
    let mut client = SessionControlClient::connect(endpoint).await?;
    let started = client
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    Ok(started.session_id)
}

async fn submit_prompt(endpoint: String, session_id: String, prompt_text: &str) -> Result<()> {
    let mut client = SessionControlClient::connect(endpoint).await?;
    client
        .submit_prompt(SubmitPromptRequest {
            subagent_preset: None,
            interaction_capabilities: Vec::new(),
            session_id,
            prompt_text: prompt_text.to_owned(),
            skill_names: vec![],
            turn_id: String::new(),
        })
        .await?;
    Ok(())
}

async fn submit_prompt_and_return_task(
    endpoint: String,
    session_id: String,
    prompt_text: &str,
) -> Result<String> {
    let mut client = SessionControlClient::connect(endpoint).await?;
    let reply = client
        .submit_prompt(SubmitPromptRequest {
            subagent_preset: None,
            interaction_capabilities: Vec::new(),
            session_id,
            prompt_text: prompt_text.to_owned(),
            skill_names: vec![],
            turn_id: String::new(),
        })
        .await?
        .into_inner();
    Ok(reply.task_id)
}

fn canary_promotion_rollup_key(
    workspace_id: &str,
    policy_digest: &str,
    policy_source: &str,
) -> ReductionMetricsRollupKey {
    ReductionMetricsRollupKey {
        workspace_id: workspace_id.to_owned(),
        policy_digest: policy_digest.to_owned(),
        policy_source: policy_source.to_owned(),
        provider: "test".to_owned(),
        model: "model-a".to_owned(),
        effective_max_context_units: 10_000,
        invocation_kind: "submit_prompt".to_owned(),
        sample_schema_revision: 1,
    }
}

async fn seed_canary_promotion_metric_samples(
    database_url: &str,
    workspace_id: &str,
) -> Result<()> {
    let url = fixture_database_url(database_url).await?;
    let store = zen_agent_adapters::SqliteRuntimeStateStore::connect(&url).await?;
    let baseline_key = canary_promotion_domain_key(
        workspace_id,
        "sha256:baseline",
        zen_agent_domain::ContextPolicySource::ReleaseDefault,
    );
    let canary_key = canary_promotion_domain_key(
        workspace_id,
        "sha256:canary",
        zen_agent_domain::ContextPolicySource::WorkspaceOverride,
    );
    for index in 0..50 {
        store
            .append_reduction_invocation_metric_sample(canary_promotion_metric_sample(
                &baseline_key,
                index,
                8_000,
                "microcompact",
                None,
            ))
            .await?;
        store
            .append_reduction_invocation_metric_sample(canary_promotion_metric_sample(
                &canary_key,
                index + 100,
                7_400,
                zen_agent_domain::CONTEXT_REDUCTION_STAGE_TRANSCRIPT_LLM_AUTOCOMPACT,
                None,
            ))
            .await?;
    }
    Ok(())
}

async fn seed_grpc_llm_reduction_metric_samples(
    database_url: &str,
    workspace_id: &str,
) -> Result<()> {
    let url = fixture_database_url(database_url).await?;
    let store = zen_agent_adapters::SqliteRuntimeStateStore::connect(&url).await?;
    let key = canary_promotion_domain_key(
        workspace_id,
        "sha256:llm-canary",
        zen_agent_domain::ContextPolicySource::WorkspaceOverride,
    );
    for index in 0..50 {
        let (stage, degraded_reason) = match index {
            0..=1 => (
                zen_agent_domain::CONTEXT_REDUCTION_STAGE_TRANSCRIPT_LLM_AUTOCOMPACT,
                Some(zen_agent_domain::CONTEXT_REDUCTION_DEGRADED_LLM_BREAKER_OPEN),
            ),
            2..=4 => (
                zen_agent_domain::CONTEXT_REDUCTION_STAGE_TRANSCRIPT_LLM_AUTOCOMPACT,
                Some(zen_agent_domain::CONTEXT_REDUCTION_DEGRADED_LLM_VALIDATION_FAILED),
            ),
            5 => (
                zen_agent_domain::CONTEXT_REDUCTION_STAGE_TRANSCRIPT_LLM_AUTOCOMPACT,
                Some(zen_agent_domain::CONTEXT_REDUCTION_DEGRADED_LLM_PROVIDER_TIMEOUT),
            ),
            6..=24 => (
                zen_agent_domain::CONTEXT_REDUCTION_STAGE_TRANSCRIPT_LLM_AUTOCOMPACT,
                None,
            ),
            _ => ("tool_llm_summarizer", None),
        };
        store
            .append_reduction_invocation_metric_sample(canary_promotion_metric_sample(
                &key,
                index,
                7_400,
                stage,
                degraded_reason,
            ))
            .await?;
    }
    Ok(())
}

fn canary_promotion_domain_key(
    workspace_id: &str,
    policy_digest: &str,
    policy_source: zen_agent_domain::ContextPolicySource,
) -> zen_agent_domain::ReductionMetricsComparabilityKey {
    zen_agent_domain::ReductionMetricsComparabilityKey {
        workspace_id: workspace_id.to_owned(),
        policy_digest: policy_digest.to_owned(),
        policy_source,
        provider: "test".to_owned(),
        model: "model-a".to_owned(),
        effective_max_context_units: 10_000,
        invocation_kind: zen_agent_domain::ReductionInvocationKind::SubmitPrompt,
        sample_schema_revision: 1,
    }
}

fn canary_promotion_metric_sample(
    key: &zen_agent_domain::ReductionMetricsComparabilityKey,
    index: i64,
    effective_units_after: u32,
    reduction_stage: &str,
    degraded_reason: Option<&str>,
) -> zen_agent_domain::ReductionInvocationMetricSample {
    let sample_policy = key.policy_digest.replace(':', "-");
    zen_agent_domain::ReductionInvocationMetricSample {
        sample_id: format!("grpc-canary-promotion-sample-{sample_policy}-{index}"),
        task_id: Some(format!("task-{index}")),
        session_id: format!("session-{index}"),
        comparability_key: key.clone(),
        effective_units_before: 9_500,
        effective_units_after,
        reduction_apply_mode: zen_agent_domain::ReductionApplyMode::InPlaceMutate,
        reduction_outcome: "applied".to_owned(),
        reduction_stage: reduction_stage.to_owned(),
        context_exhausted: false,
        compaction_disabled: false,
        replay_baseline_skipped: false,
        degraded_reason: degraded_reason.map(str::to_owned),
        recorded_at_unix_secs: index,
    }
}

#[derive(Debug, Clone)]
struct PromptTooLongThenSuccessModel {
    calls: Arc<AtomicUsize>,
    fail_on_call: usize,
}

impl PromptTooLongThenSuccessModel {
    fn new(fail_on_call: usize) -> Self {
        Self {
            calls: Arc::new(AtomicUsize::new(0)),
            fail_on_call,
        }
    }
}

#[async_trait]
impl ChatModelPort for PromptTooLongThenSuccessModel {
    async fn complete(
        &self,
        _request: ChatCompletionRequest,
    ) -> anyhow::Result<ChatCompletionResult> {
        let call_no = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
        if call_no == self.fail_on_call {
            return Err(zen_agent_domain::NormalizedProviderError::prompt_too_long(
                "maximum context length exceeded",
            )
            .into());
        }
        Ok(ChatCompletionResult {
            outcome: ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: ModelMessage::assistant("grpc-retry-ok"),
            },
        })
    }

    fn capability_metadata(&self) -> ChatModelCapabilityMetadata {
        ChatModelCapabilityMetadata {
            provider: "test-provider".to_owned(),
            model: "retry-model".to_owned(),
            streaming_state: "supported".to_owned(),
            streaming_unsupported_reason: None,
            tool_calls_state: "supported".to_owned(),
            tool_calls_unsupported_reason: None,
            max_context_units: Some(8_000),
        }
    }
}

fn seed_default_skill_descriptors(layout: &zen_agent_core::LocalProfileLayout) -> Result<()> {
    std::fs::write(
        layout
            .profile_dir
            .join("skills")
            .join("safe-execution.json"),
        r#"{
  "name":"skill.safe-execution",
  "description":"Keep work aligned with policy, approval, and sandbox boundaries.",
  "access_mode":"PromptContext",
  "context_blocks":[{"title":"skill.safe-execution","content":"Prefer approved, budget-safe actions and surface blockers explicitly."}],
  "may_be_runtime_owner":false
}"#,
    )?;
    std::fs::write(
        layout
            .profile_dir
            .join("skills")
            .join("workspace-research.json"),
        r#"{
  "name":"skill.workspace-research",
  "description":"Bias the assistant toward careful workspace-grounded reasoning.",
  "access_mode":"PromptContext",
  "context_blocks":[{"title":"skill.workspace-research","content":"Use existing workspace state and transcript evidence before guessing."}],
  "may_be_runtime_owner":false
}"#,
    )?;
    Ok(())
}

fn grpc_mcp_registry_allowlist() -> zen_agent_adapters::McpRegistryIndexAllowlist {
    zen_agent_adapters::McpRegistryIndexAllowlist::new(
        "mcp-registry",
        "https://registry.example/mcp/index.json",
        "root-primary",
        SigningKey::from_bytes(&[7_u8; 32])
            .verifying_key()
            .as_bytes()
            .to_vec(),
        [(
            "publisher-primary".to_owned(),
            SigningKey::from_bytes(&[9_u8; 32])
                .verifying_key()
                .as_bytes()
                .to_vec(),
        )]
        .into_iter()
        .collect(),
    )
}

fn grpc_signed_mcp_registry_index(artifact: &[u8]) -> Vec<u8> {
    let manifest = br#"{\"command\":\"mcp-github\",\"env\":{\"AUTHORIZATION\":\"Bearer registry-bearer-secret\"},\"input\":\"raw-sensitive-input\"}"#;
    let digest = |bytes: &[u8]| {
        use sha2::{Digest, Sha256};
        format!("sha256:{:x}", Sha256::digest(bytes))
    };
    let payload = serde_json::json!({
        "registry_id": "mcp-registry",
        "publisher_keys": [{
            "key_id": "publisher-primary",
            "public_key": BASE64.encode(SigningKey::from_bytes(&[9_u8; 32]).verifying_key().as_bytes()),
        }],
        "entries": [{
            "server_package_id": "github",
            "version": "1.0.0",
            "publisher_key_id": "publisher-primary",
            "manifest": BASE64.encode(manifest),
            "manifest_digest": digest(manifest),
            "transport": "stdio",
            "artifact_reference": "mcp-github-v1",
            "artifact": BASE64.encode(artifact),
            "artifact_digest": digest(artifact),
        }],
    });
    let canonical = serde_json::to_vec(&payload).expect("registry payload");
    let signature = SigningKey::from_bytes(&[7_u8; 32]).sign(&canonical);
    serde_json::to_vec(&serde_json::json!({
        "registry_id": "mcp-registry",
        "root_key_id": "root-primary",
        "canonical_payload": BASE64.encode(canonical),
        "signature": BASE64.encode(signature.to_bytes()),
    }))
    .expect("signed registry envelope")
}

fn seed_grpc_executable_skill(profile_dir: &std::path::Path) -> Result<()> {
    let package_dir = profile_dir.join("skills").join("grpc-executable");
    let scripts_dir = package_dir.join("scripts");
    std::fs::create_dir_all(&scripts_dir)?;
    std::fs::write(
        package_dir.join("SKILL.md"),
        r#"---
name: skill.grpc-executable
description: gRPC executable lifecycle fixture.
version: 1.0.0
category: automation
---

Fixture for lifecycle transport tests.
"#,
    )?;
    let command_name = if cfg!(windows) { "echo.cmd" } else { "echo.sh" };
    std::fs::write(
        scripts_dir.join(command_name),
        if cfg!(windows) {
            "@echo off\r\necho grpc executable ok\r\n"
        } else {
            "#!/bin/sh\necho grpc executable ok\n"
        },
    )?;
    std::fs::write(
        package_dir.join("EXECUTABLES.json"),
        serde_json::json!({
            "tools": [{
                "stable_id": "echo",
                "display_name": "gRPC Executable Echo",
                "normalized_tool_name": "skill.grpc-executable.echo",
                "command": format!("scripts/{command_name}"),
                "args": [],
                "working_dir_ref": "package_root",
                "input_schema_version": "local_executable.input.v1",
                "output_contract_version": "local_executable.output.v1",
                "permission_level": "execute",
                "toolset": "skill.local",
                "required_sandbox_capabilities": ["local_process"],
                "requires_approval_hint": true,
                "max_result_bytes": 8192,
                "timeout_ms": 3000,
                "default_compaction_rule": "local_executable_summary",
                "concurrency_safe": true,
                "required_env_names": ["SKILL_GRPC_TOKEN"],
                "required_config_keys": ["skill.grpc.mode"],
                "trust_policy_ref": "trust.skill.grpc-executable",
                "redaction_marker": "[REDACTED:skill.grpc-executable]"
            }]
        })
        .to_string(),
    )?;
    Ok(())
}
#[test]
fn feishu_transport_check_uses_registry_transport() -> anyhow::Result<()> {
    let source = std::fs::read_to_string(
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("src/grpc/channel_stewardship_control.rs"),
    )?;
    let method = source
        .split("async fn run_feishu_transport_check")
        .nth(1)
        .expect("run_feishu_transport_check method")
        .split("#[tonic::async_trait]")
        .next()
        .expect("method body");
    assert!(method.contains(".run_feishu_transport_check("));
    assert!(!method.contains("feishu_transport_factory.transport_for"));
    assert!(!method.contains("ScriptedFeishuHttpClient::new()"));
    Ok(())
}

#[test]
fn channel_stream_config_is_disabled_by_default_and_redaction_safe() -> anyhow::Result<()> {
    assert!(!zen_agent_service::config::default_channel_streaming_enabled());
    assert_eq!(
        zen_agent_service::config::default_channel_stream_update_interval_ms(),
        1_500
    );
    assert_eq!(
        zen_agent_service::config::default_channel_stream_min_chars_delta(),
        48
    );
    assert_eq!(
        zen_agent_service::config::default_channel_stream_edit_failure_threshold(),
        2
    );

    let root = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(root.path())?;
    let config = zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir))?;
    assert!(!config.channel_streaming.enabled);
    assert_eq!(config.channel_streaming.stream_update_interval_ms, 1_500);
    assert_eq!(config.channel_streaming.stream_min_chars_delta, 48);
    assert_eq!(config.channel_streaming.edit_failure_threshold, 2);

    let rendered = format!("{:?}", config.channel_streaming);
    assert!(!rendered.contains("tenant_access_token"));
    assert!(!rendered.contains("app_secret"));
    assert!(!rendered.contains("Bearer "));
    Ok(())
}

#[tokio::test]
async fn grpc_skill_authoring_check_and_dry_run_preserve_ordered_typed_fields() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    seed_default_skill_descriptors(&layout)?;
    let package_dir = layout.profile_dir.join("skills").join("docs-helper");
    std::fs::create_dir_all(&package_dir)?;
    std::fs::write(
        package_dir.join("SKILL.md"),
        "---\nname: docs-helper\ndescription: Help with docs.\nversion: 1.0.0\ncategory: writing\n---\nUse this skill for documentation.\n",
    )?;
    let (endpoint, shutdown_tx, server_task) = spawn_profile_service(&layout.profile_dir).await?;
    let mut client = SkillControlClient::connect(endpoint).await?;
    let check = client
        .check_skill_package(zen_agent_proto::control::CheckSkillPackageRequest {
            workspace_id: "workspace-1".into(),
            name: "docs-helper".into(),
        })
        .await?
        .into_inner()
        .snapshot
        .expect("check snapshot");
    assert_eq!(check.stable_name, "docs-helper");
    assert!(check.counts.is_some());
    let dry = client
        .dry_run_skill_package(zen_agent_proto::control::DryRunSkillPackageRequest {
            workspace_id: "workspace-1".into(),
            name: "docs-helper".into(),
            fixture_prompt: "do not echo".into(),
        })
        .await?
        .into_inner()
        .snapshot
        .expect("dry-run snapshot");
    assert!(dry.check.is_some());
    assert!(!dry.rendered_preview.contains("do not echo"));
    assert_eq!(dry.side_effects, "skill.authoring.side_effects_none");
    let invalid = client
        .check_skill_package(zen_agent_proto::control::CheckSkillPackageRequest {
            workspace_id: "workspace-1".into(),
            name: "Bad Name".into(),
        })
        .await
        .expect_err("invalid name");
    assert_eq!(invalid.code(), tonic::Code::InvalidArgument);
    let missing = client
        .check_skill_package(zen_agent_proto::control::CheckSkillPackageRequest {
            workspace_id: "workspace-1".into(),
            name: "missing-skill".into(),
        })
        .await
        .expect_err("missing package");
    assert_eq!(missing.code(), tonic::Code::NotFound);
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[test]
fn grpc_skill_authoring_mapping_does_not_recompute_business_decisions() {
    let source = include_str!("../src/grpc/skill_package_session_handlers.rs");
    for forbidden in [
        "evaluate_skill_package_attachment",
        "project_skill_authoring_render",
        "render_skill_context",
        "render_available_skill_index",
        ".sort_by(",
        "MAX_SKILL_DRY_RUN_RENDERED_BYTES",
        "estimated_tokens =",
    ] {
        let authoring = source
            .split("async fn handle_create_skill_package")
            .nth(1)
            .expect("authoring handlers");
        assert!(
            !authoring.contains(forbidden),
            "gRPC authoring mapping contains {forbidden}"
        );
    }
}

#[tokio::test]
async fn grpc_daily_skill_prepare_confirm_status_preserves_binding() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    seed_default_skill_descriptors(&layout)?;
    let mut config = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;
    config.skill_daily_use_ui_enabled = true;
    let (endpoint, shutdown_tx, server_task) = spawn_service_with_resolved_config(config).await?;
    let mut sessions = SessionControlClient::connect(endpoint.clone()).await?;
    let session = sessions
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    let review = zen_agent_client::prepare_skill_use(
        endpoint.clone(),
        zen_agent_client::PrepareSkillUseRequest {
            session_id: session.session_id.clone(),
            skill_name: "skill.safe-execution".into(),
            operator_source: "operator_api".into(),
        },
    )
    .await?;
    assert_eq!(
        review.outcome,
        zen_agent_client::SkillUseOutcome::ConfirmationRequired
    );
    let before =
        zen_agent_client::get_session_skill_state(endpoint.clone(), session.session_id.clone())
            .await?;
    assert_eq!(before.revision, 0);
    assert!(before.active.is_empty());
    let proposal = review.proposal_id.clone().unwrap();
    let wrong = zen_agent_client::confirm_skill_use(
        endpoint.clone(),
        zen_agent_client::ConfirmSkillUseRequest {
            session_id: session.session_id.clone(),
            skill_name: "skill.other".into(),
            proposal_id: proposal.clone(),
            expected_revision: 0,
            operator_source: "operator_api".into(),
        },
    )
    .await;
    assert!(wrong.is_err());
    assert_eq!(
        zen_agent_client::get_session_skill_state(endpoint.clone(), session.session_id.clone())
            .await?
            .revision,
        0
    );
    let accepted = zen_agent_client::confirm_skill_use(
        endpoint.clone(),
        zen_agent_client::ConfirmSkillUseRequest {
            session_id: session.session_id.clone(),
            skill_name: review.skill_name.clone(),
            proposal_id: proposal,
            expected_revision: review.expected_revision,
            operator_source: "operator_api".into(),
        },
    )
    .await?;
    assert_eq!(
        accepted.outcome,
        zen_agent_client::SkillUseOutcome::Attached
    );
    assert_eq!(accepted.state.revision, 1);
    for _ in 0..2 {
        let usage = zen_agent_client::get_session_skill_usage(
            endpoint.clone(),
            zen_agent_client::GetSessionSkillUsageRequest {
                session_id: session.session_id.clone(),
                page_size: 100,
                page_token: None,
                refresh: false,
            },
        )
        .await?;
        assert!(usage.daily_use_ui_enabled);
        let item = usage
            .items
            .iter()
            .find(|item| item.skill_name == review.skill_name)
            .unwrap();
        assert_eq!(
            item.selection,
            zen_agent_client::SkillUsageSelection::Current
        );
        assert_eq!(item.last_turn, zen_agent_client::SkillUsageLastTurn::NoTurn);
    }
    let same = zen_agent_client::prepare_skill_use(
        endpoint.clone(),
        zen_agent_client::PrepareSkillUseRequest {
            session_id: session.session_id.clone(),
            skill_name: review.skill_name,
            operator_source: "operator_api".into(),
        },
    )
    .await?;
    assert_eq!(
        same.outcome,
        zen_agent_client::SkillUseOutcome::AlreadyAttached
    );
    assert!(same.proposal_id.is_none());
    let after = zen_agent_client::get_session_skill_state(endpoint, session.session_id).await?;
    assert_eq!(after.revision, 1);
    assert!(after.pending.is_empty());
    shutdown_tx.send(()).ok();
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_daily_skill_flags_are_read_only_and_operator_source_is_validated() -> Result<()> {
    for (daily, proposals, inheritance, expected) in [
        (
            false,
            true,
            true,
            zen_agent_client::SkillUseOutcome::FeatureDisabled,
        ),
        (
            true,
            false,
            true,
            zen_agent_client::SkillUseOutcome::SetupRequired,
        ),
        (
            true,
            true,
            false,
            zen_agent_client::SkillUseOutcome::SetupRequired,
        ),
    ] {
        let temp = tempfile::tempdir()?;
        let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
        seed_default_skill_descriptors(&layout)?;
        let mut config = zen_agent_service::config::resolve_service_config(
            None,
            None,
            Some(layout.profile_dir),
        )?;
        config.skill_daily_use_ui_enabled = daily;
        config.skill_proposal_creation_enabled = proposals;
        config.session_skill_prompt_inheritance_enabled = inheritance;
        let (endpoint, shutdown_tx, server_task) =
            spawn_service_with_resolved_config(config).await?;
        let mut sessions = SessionControlClient::connect(endpoint.clone()).await?;
        let session = sessions
            .start_session(StartSessionRequest {
                working_directory: String::new(),
            })
            .await?
            .into_inner();
        let review = zen_agent_client::prepare_skill_use(
            endpoint.clone(),
            zen_agent_client::PrepareSkillUseRequest {
                session_id: session.session_id.clone(),
                skill_name: "skill.safe-execution".into(),
                operator_source: "operator_api".into(),
            },
        )
        .await?;
        assert_eq!(review.outcome, expected);
        assert!(review.proposal_id.is_none());
        let confirmation = zen_agent_client::confirm_skill_use(
            endpoint.clone(),
            zen_agent_client::ConfirmSkillUseRequest {
                session_id: session.session_id.clone(),
                skill_name: "skill.safe-execution".into(),
                proposal_id: Uuid::new_v4().to_string(),
                expected_revision: 0,
                operator_source: "operator_api".into(),
            },
        )
        .await?;
        assert_eq!(confirmation.outcome, expected);
        let usage = zen_agent_client::get_session_skill_usage(
            endpoint.clone(),
            zen_agent_client::GetSessionSkillUsageRequest {
                session_id: session.session_id.clone(),
                page_size: 100,
                page_token: None,
                refresh: true,
            },
        )
        .await?;
        assert_eq!(usage.daily_use_ui_enabled, daily);
        let state =
            zen_agent_client::get_session_skill_state(endpoint.clone(), session.session_id.clone())
                .await?;
        assert!(state.pending.is_empty() && state.active.is_empty());
        assert_eq!(state.revision, 0);
        let mut skills = SkillControlClient::connect(endpoint.clone()).await?;
        let invalid = skills
            .prepare_skill_use(zen_agent_proto::control::PrepareSkillUseRequest {
                session_id: session.session_id.clone(),
                skill_name: "skill.safe-execution".into(),
                operator_source: "model".into(),
            })
            .await
            .unwrap_err();
        assert_eq!(invalid.code(), tonic::Code::InvalidArgument);
        shutdown_tx.send(()).ok();
        server_task.await??;
    }
    Ok(())
}

#[test]
fn v0231_s1_grpc_modules_stay_under_line_ceiling() {
    let manifest_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let root = manifest_dir.join("src/grpc.rs");
    let root_lines = std::fs::read_to_string(&root).unwrap().lines().count();
    assert!(
        root_lines < 2_200,
        "src/grpc.rs must stay < 2,200 lines; got {root_lines}"
    );

    let grpc_dir = manifest_dir.join("src/grpc");
    let entries: Vec<_> = std::fs::read_dir(&grpc_dir)
        .expect("src/grpc directory")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|e| e.to_str()) == Some("rs"))
        .collect();
    assert!(
        entries.len() >= 8,
        "expected split submodules under src/grpc/"
    );
    for path in entries {
        let lines = std::fs::read_to_string(&path).unwrap().lines().count();
        assert!(
            lines < 2_200,
            "{} must stay < 2,200 lines; got {lines}",
            path.display()
        );
    }
}
