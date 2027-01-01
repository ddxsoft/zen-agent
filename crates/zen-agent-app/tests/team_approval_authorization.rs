use anyhow::Result;
use async_trait::async_trait;
use std::{
    collections::BTreeSet,
    path::Path,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
};
use time::{Duration, OffsetDateTime};
use zen_agent_adapters::{
    migrate_approval_authority_v0200, SqliteApprovalAuthorityStore, SqliteRuntimeStateStore,
};
use zen_agent_app::{
    team_execution::TeamExecutionService, workspace::WorkspaceService, RespondApprovalOptions,
    RuntimeBuilder, SubmitPromptInput, TrustedIngressContext,
};
use zen_agent_domain::*;
use zen_agent_ports::*;

#[derive(Clone, Default)]
struct ApprovalCapture(Arc<Mutex<Vec<ChatCompletionRequest>>>, Option<u32>);

#[async_trait]
impl ChatModelPort for ApprovalCapture {
    fn max_context_units(&self) -> Option<u32> {
        self.1
    }

    fn supports_bounded_attempts(&self) -> bool {
        true
    }

    async fn complete(&self, _: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        anyhow::bail!("team model must use a bounded attempt")
    }

    async fn complete_bounded_attempt(
        &self,
        request: ChatCompletionRequest,
        _: &ModelAttemptContext,
        _: u32,
    ) -> Result<ChatCompletionWithUsage> {
        let mut requests = self.0.lock().unwrap();
        requests.push(request);
        let outcome = match requests.len() {
            1 => ChatCompletionOutcome::ToolCalls {
                tool_calls: vec![ModelToolCall {
                    tool_call_id: "approved-call".into(),
                    tool_name: "native.shell.run".into(),
                    arguments_json: r#"{"command":"echo ok"}"#.into(),
                }],
            },
            _ => ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: ModelMessage::assistant("done"),
            },
        };
        Ok(ChatCompletionWithUsage {
            completion: ChatCompletionResult { outcome },
            usage: Some(NormalizedProviderUsage {
                input_tokens: Some(10),
                output_tokens: Some(2),
                total_tokens: Some(12),
            }),
        })
    }
}

struct ApprovalContainer {
    revoke_on_exec: Option<Arc<SqliteRuntimeStateStore>>,
    calls: AtomicUsize,
}

#[async_trait]
impl SessionContainerPort for ApprovalContainer {
    async fn measure_workspace(&self, _: &SessionContainerSpec) -> Result<u64> {
        Ok(0)
    }

    fn execution_identity(&self) -> Option<String> {
        Some("approval-container".into())
    }

    async fn ensure_running(&self, _: &SessionContainerSpec) -> Result<()> {
        Ok(())
    }

    async fn stop(&self, _: &SessionContainerSpec) -> Result<()> {
        Ok(())
    }

    async fn reconcile(&self, _: &SessionContainerSpec) -> Result<SessionContainerObservation> {
        Ok(SessionContainerObservation::Stopped)
    }

    async fn exec(
        &self,
        spec: &SessionContainerSpec,
        command: SessionCommand,
    ) -> Result<SessionCommandOutput> {
        let request: ToolExecutionRequest = serde_json::from_slice(&command.stdin)?;
        assert_eq!(request.tool_name, "native.shell.run");
        self.calls.fetch_add(1, Ordering::SeqCst);
        if let Some(store) = &self.revoke_on_exec {
            store
                .set_user_enabled(&spec.identity.owner_id, false)
                .await?;
        }
        Ok(SessionCommandOutput {
            exit_code: 0,
            stderr: vec![],
            stdout: serde_json::to_vec(&ToolExecutionResult::succeeded(
                r#"{"exit_code":0,"stdout":"ok","stderr":"","timed_out":false}"#,
            ))?,
        })
    }
}

async fn seed_approval_memories(
    store: &SqliteRuntimeStateStore,
    session: &SessionRecord,
    sibling: &SessionRecord,
    other_owner: UserId,
) -> Result<()> {
    let memory = |marker: &str| {
        MemoryRecord::new_user(
            "orchidledger".into(),
            format!("orchidledger {marker}"),
            OffsetDateTime::now_utc(),
        )
    };
    store.create_memory(memory("LOCAL_ONLY")).await?;
    store
        .create_memory_for_owner(&session.owner_id, memory("OWNER_A"))
        .await?;
    store
        .create_memory_for_owner(&other_owner, memory("OWNER_B"))
        .await?;
    let now = OffsetDateTime::now_utc();
    // Each accepted ID targets this workspace. One stale ID references a sibling session.
    let workspace_rule = |marker: &str| {
        MemoryRecord::new_workspace(
            session.workspace_id.clone(),
            "routing".into(),
            marker.into(),
            now,
        )
    };
    let sibling_rule = MemoryRecord::new_session(
        sibling.workspace_id.clone(),
        sibling.session_id.clone(),
        None,
        "routing".into(),
        "RULE_SIBLING".into(),
        now,
    );
    for (owner, record) in [
        (session.owner_id, workspace_rule("RULE_A")),
        (other_owner, workspace_rule("RULE_B")),
        (session.owner_id, sibling_rule),
    ] {
        let rule = store.create_memory_for_owner(&owner, record).await?;
        let mut candidate = MemoryDepositionCandidate::new(
            session.workspace_id.clone(),
            MemoryScope::Workspace,
            MemoryDepositionKind::ToolRule,
            MemoryDepositionSource::ToolOutcome,
            format!("tool:native.fs.search:{}", rule.memory_id.0),
            rule.content,
            "repeated use".into(),
            "high".into(),
            now,
        )?;
        candidate.state = MemoryDepositionState::Accepted;
        candidate.accepted_memory_id = Some(rule.memory_id);
        let saved = store.persist_memory_deposition_candidate(candidate).await?;
        assert_eq!(saved.state, MemoryDepositionState::Accepted);
    }
    for (owner_id, marker) in [(session.owner_id, "PROFILE_A"), (other_owner, "PROFILE_B")] {
        store
            .upsert_profile_fact(ProfileFact {
                profile_fact_id: ProfileFactId(uuid::Uuid::new_v4()),
                owner_id,
                profile_key: "response_style".into(),
                workspace_id: None,
                kind: ProfileFactKind::Preference,
                scope: ProfileFactScope::User,
                state: ProfileFactState::Active,
                value: marker.into(),
                explanation: "fixture".into(),
                confidence: 90,
                stable_evidence_count: 1,
                source_experience_ids: vec![ExperienceRecordId(uuid::Uuid::new_v4())],
                disabled_reason: None,
                reset_at: None,
                created_at: now,
                updated_at: now,
            })
            .await?;
    }
    let mut external = memory("OTHER_SOURCE");
    external.external_scope = Some("project:other".into());
    store
        .create_memory_for_owner(&session.owner_id, external)
        .await?;
    Ok(())
}

async fn seed_approval_evidence(
    store: &SqliteRuntimeStateStore,
    session: &SessionRecord,
    sibling: &SessionRecord,
    task_id: TaskId,
) -> Result<()> {
    let now = OffsetDateTime::now_utc();
    let evidence = |source: &SessionRecord, task_id: Option<TaskId>, marker: &str| {
        let kind = MemoryEvidenceSourceKind::RuntimeEvent;
        MemoryEvidenceChunk::new(
            MemoryEvidenceChunkId::from_content_address(marker, kind.as_str(), marker, 0, "test"),
            source.workspace_id.clone(),
            marker,
            0,
            90,
            MemoryEvidenceLifecycleState::Admitted,
            MemoryEvidenceReviewState::Accepted,
            MemoryEvidenceProvenance {
                source_kind: kind,
                source_identity: marker.into(),
                source_session_id: Some(source.session_id.clone()),
                source_task_id: task_id,
                source_goal_id: None,
                source_tool_call_id: None,
                source_channel_id: None,
                source_runtime_event_id: None,
                captured_at: now,
                normalization_version: "test".into(),
            },
            now,
        )
    };
    store
        .ingest_memory_evidence(MemoryEvidenceIngestBatch {
            workspace_id: session.workspace_id.clone(),
            chunks: vec![
                evidence(session, Some(task_id), "EVIDENCE_CURRENT")?,
                evidence(session, None, "EVIDENCE_SESSION")?,
                evidence(sibling, None, "EVIDENCE_SIBLING")?,
                evidence(
                    session,
                    Some(TaskId(uuid::Uuid::new_v4())),
                    "EVIDENCE_STALE",
                )?,
            ],
            source_links: vec![],
            created_at: now,
        })
        .await?;
    Ok(())
}

#[derive(Clone, Copy)]
enum Revocation {
    None,
    DuringTool,
    AfterAssembly,
}

#[derive(Clone, Copy, PartialEq)]
enum EarlierHistory {
    Empty,
    Frontier,
    RestartWithFrontier,
    CorruptedWhileWaiting,
    CheckpointCorruptedWhileWaiting,
}

async fn seed_approval_frontier(
    store: &SqliteRuntimeStateStore,
    session: &SessionRecord,
) -> Result<SessionContextProjectionRecord> {
    let mut sequence = store
        .summarize_session_events(&session.session_id)
        .await?
        .last_sequence_no
        .unwrap_or_default();
    let first = sequence + 1;
    for (event_kind, payload_json) in [
        (
            RuntimeEventKind::UserPromptSubmitted,
            serde_json::json!({"turn_id":"prior","prompt_text":"only edit EARLY_A"}),
        ),
        (
            RuntimeEventKind::AssistantTurnCompleted,
            serde_json::json!({"turn_id":"prior","task_id":"earlier","assistant_text":"ok"}),
        ),
    ] {
        sequence += 1;
        store
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(uuid::Uuid::new_v4()),
                session_id: session.session_id.clone(),
                sequence_no: sequence,
                event_kind,
                payload_json: payload_json.to_string(),
                recorded_at: OffsetDateTime::now_utc(),
            })
            .await?;
    }
    let mut summary = DeterministicFoldSummaryV1::empty();
    let value = format!(
        "User quotation: {}",
        serde_json::to_string("only edit EARLY_A")?
    );
    summary.constraints.push(FrontierFact {
        stable_key: FrontierProjectionPayloadV1::constraint_key(&session.session_id, &value),
        value,
        source_range: SourceSequenceRange::new(first, first)?,
    });
    let payload = FrontierProjectionPayloadV1 {
        schema_version: FRONTIER_SUMMARY_SCHEMA_VERSION,
        source_first_sequence_no: 1,
        source_last_sequence_no: sequence,
        source_event_count: usize::try_from(sequence)?,
        summary,
    };
    let projection = SessionContextProjectionRecord::new_for_compression(
        session.session_id.clone(),
        session.workspace_id.clone(),
        1,
        sequence,
        payload.source_event_count,
        "deterministic_frontier_v1".into(),
        serde_json::to_string(&payload)?,
        OffsetDateTime::now_utc(),
    );
    let checkpoint = CompactionCheckpointRecord::new(
        session.session_id.clone(),
        CompressionLayer::PromptReplay,
        "deterministic_frontier_v1",
        1,
        sequence,
        4096,
        projection.compressed_transcript.len(),
        1024,
        projection.compressed_transcript.chars().count().div_ceil(4),
        "frontier_summary_v1",
        "folded_contiguous_prefix",
        Some(projection.projection_id.0.to_string()),
        None,
    )?;
    let result = store
        .compare_and_advance_session_frontier(FrontierCommitCommand {
            expected: ExpectedFrontier::Absent {
                session_id: session.session_id.clone(),
                workspace_id: session.workspace_id.clone(),
            },
            candidate_projection: projection.clone(),
            candidate_checkpoint: checkpoint,
        })
        .await?;
    assert!(matches!(result, FrontierCommitOutcome::Advanced { .. }));
    Ok(projection)
}

async fn resume_ordinary_approval(
    revocation: Revocation,
    window: Option<u32>,
) -> Result<ApprovalCapture> {
    resume_with_history(revocation, window, EarlierHistory::Empty).await
}

async fn resume_with_history(
    revocation: Revocation,
    window: Option<u32>,
    history: EarlierHistory,
) -> Result<ApprovalCapture> {
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("runtime.db");
    let migrated = migrate_approval_authority_v0200(&path).await?;
    let store = Arc::new(
        SqliteRuntimeStateStore::connect_v0200_fenced(
            &path,
            ApprovalTtlPolicy::new(600, 28800, 86400)?,
        )
        .await?,
    );
    let user = |name: &str| TeamUser {
        user_id: UserId(uuid::Uuid::new_v4()),
        display_name: name.into(),
        org_role: OrgRole::Member,
        enabled: true,
    };
    let a = user("A");
    let b = user("B");
    store.create_user(&a).await?;
    store.create_user(&b).await?;
    let actor = ActorContext::from_verified(&a, ExecutionOrigin::LocalInteractive);
    let ingress = || -> Result<_> {
        TrustedIngressContext::local_loopback_control_plane(
            "127.0.0.1:10001".parse()?,
            Some("127.0.0.1:10002".parse()?),
        )?
        .with_actor(actor.clone())
    };
    let container = Arc::new(ApprovalContainer {
        revoke_on_exec: matches!(revocation, Revocation::DuringTool).then(|| store.clone()),
        calls: AtomicUsize::new(0),
    });
    let workspace = Arc::new(
        WorkspaceService::new(store.clone(), temp.path().join("users"))?
            .with_session_containers(container.clone()),
    );
    let session = workspace.create_session(&actor, None, None).await?;
    let sibling = workspace.create_session(&actor, None, None).await?;
    let capture = ApprovalCapture(Default::default(), window);
    if history != EarlierHistory::Empty {
        seed_approval_frontier(&store, &session).await?;
    }
    let open = || {
        RuntimeBuilder::sqlite_defaults()
            .with_team_enforced(true)
            .with_team_model_max_output_tokens(32)
            .with_team_risk_policy_path(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../packaging/policies/team-risk-policy.toml"),
            )
            .with_database_url(format!("sqlite://{}", path.display()))
            .with_sqlite_runtime_state_store((*store).clone())
            .with_workspace_root(temp.path().join("users"))
            .with_session_workspace(workspace.clone())
            .build_with_chat_model(capture.clone())
    };
    let mut app = open().await?;
    let waiting = app
        .session()
        .submit_prompt_from_ingress(
            SubmitPromptInput {
                session_id: session.session_id.0.to_string(),
                turn_id: None,
                skill_names: vec![],
                prompt_text: "orchidledger".into(),
            },
            ingress()?,
        )
        .await?;
    assert_eq!(waiting.task_lifecycle_state, "WAITING_APPROVAL");
    assert_eq!(capture.0.lock().unwrap().len(), 1);

    if history == EarlierHistory::RestartWithFrontier {
        drop(app);
        app = open().await?;
    }
    if matches!(
        history,
        EarlierHistory::CorruptedWhileWaiting | EarlierHistory::CheckpointCorruptedWhileWaiting
    ) {
        let pool = sqlx::SqlitePool::connect_with(
            sqlx::sqlite::SqliteConnectOptions::new().filename(&migrated.database_path),
        )
        .await?;
        let statement = match history {
            EarlierHistory::CorruptedWhileWaiting => "UPDATE session_context_projections SET compressed_transcript='{}' WHERE session_id=?",
            _ => "UPDATE compaction_checkpoints SET output_bytes='bad' WHERE session_id=? AND trigger_reason='deterministic_frontier_v1'",
        };
        let changed = sqlx::query(statement)
            .bind(session.session_id.0.to_string())
            .execute(&pool)
            .await?;
        assert_eq!(changed.rows_affected(), 1);
        pool.close().await;
    }
    let projection_before = store
        .get_latest_session_projection_row_envelope(&session.session_id)
        .await?;
    // Seed after the first call so replaying a saved prompt cannot satisfy the assertion.
    seed_approval_memories(&store, &session, &sibling, b.user_id).await?;
    seed_approval_evidence(
        &store,
        &session,
        &sibling,
        TaskId(uuid::Uuid::parse_str(&waiting.task_id)?),
    )
    .await?;

    let signal_count = || async {
        store
            .list_session_events_by_kinds(&session.session_id, &["ContextSignalEmitted"])
            .await
            .map(|events| events.len())
    };
    let previous_signals = signal_count().await?;
    if matches!(revocation, Revocation::AfterAssembly) {
        // The first request is already waiting. Stop this session as replay emits its signal.
        let pool = sqlx::SqlitePool::connect_with(
            sqlx::sqlite::SqliteConnectOptions::new().filename(&migrated.database_path),
        )
        .await?;
        sqlx::query(&format!(
            "CREATE TRIGGER stop_on_replay AFTER INSERT ON runtime_events
             WHEN NEW.session_id = '{}' AND NEW.event_kind = 'ContextSignalEmitted'
             BEGIN UPDATE sessions SET governance_stop_required = 1 WHERE session_id = NEW.session_id; END",
            session.session_id.0
        ))
        .execute(&pool)
        .await?;
        pool.close().await;
    }
    let approved = app
        .task()
        .respond_approval_from_ingress(
            waiting.approval_request_id.expect("pending tool approval"),
            "approve".into(),
            "fixture".into(),
            RespondApprovalOptions {
                requested_scope: Some(ApprovalScope::Once),
                ..Default::default()
            },
            ingress()?,
        )
        .await;
    if history != EarlierHistory::Empty {
        assert_eq!(
            projection_before,
            store
                .get_latest_session_projection_row_envelope(&session.session_id)
                .await?,
            "approval changed the frozen projection"
        );
        let requests = capture.0.lock().unwrap();
        for (index, request) in requests.iter().enumerate() {
            assert!(
                request.messages.iter().any(|message| {
                    message
                        .content
                        .contains("ZEN_AGENT_DETERMINISTIC_FRONTIER_V1")
                        && message.content.contains("only edit EARLY_A")
                }),
                "lost protected projection on request {index}"
            );
        }
        if matches!(
            history,
            EarlierHistory::CorruptedWhileWaiting | EarlierHistory::CheckpointCorruptedWhileWaiting
        ) {
            assert_eq!(requests.len(), 1);
            assert!(approved.is_err());
            drop(requests);
            return Ok(capture);
        }
    }
    assert_eq!(container.calls.load(Ordering::SeqCst), 1);
    match revocation {
        Revocation::None => {
            assert_eq!(approved?.task_lifecycle_state, "COMPLETED");
            verify_approval_budget(&store, &session.session_id, &capture).await?;
        }
        Revocation::DuringTool => {
            assert!(approved.is_err());
            assert_eq!(
                signal_count().await?,
                previous_signals,
                "revocation must stop replay before context assembly"
            );
        }
        Revocation::AfterAssembly => {
            assert_eq!(signal_count().await?, previous_signals + 1);
            assert_eq!(
                capture.0.lock().unwrap().len(),
                1,
                "replay reached the provider after revocation"
            );
            assert!(
                matches!(approved, Err(error) if error.chain().any(|cause| cause.to_string() == "team.execution.denied"))
            );
        }
    }
    Ok(capture)
}

async fn verify_approval_budget(
    store: &SqliteRuntimeStateStore,
    session_id: &SessionId,
    capture: &ApprovalCapture,
) -> Result<()> {
    let attempts = store
        .list_session_events_by_kinds(session_id, &["ModelCallStarted"])
        .await?;
    let guards = store
        .list_session_events_by_kinds(session_id, &["ContextFinalGuardEvaluated"])
        .await?;
    let requests = capture.0.lock().unwrap();
    assert_eq!(attempts.len(), 2);
    assert_eq!(guards.len(), 2);
    assert_eq!(requests.len(), 2);
    for ((attempt, guard), request) in attempts.iter().zip(&guards).zip(requests.iter()) {
        let started: ModelCallStartedPayload = serde_json::from_str(&attempt.payload_json)?;
        let guard: ContextFinalGuardEvaluatedPayload = serde_json::from_str(&guard.payload_json)?;
        let estimate = zen_agent_app::estimate_request_units_for_test(request, 128);
        eprintln!(
            "window={:?} mode={} tools={} messages={} schemas={} total={} limit={}",
            capture.1,
            started.context_request_source,
            request.tools.len(),
            estimate.message_units,
            estimate.tool_schema_units,
            estimate.total_input_units,
            guard.hard_input_limit_units
        );
        assert_eq!(started.context_request_source, "planned");
        assert_eq!(started.attempt_id, guard.attempt_id);
        assert!(guard.provider_call_allowed);
        assert_eq!(guard.estimated_input_units, estimate.total_input_units);
        assert!(estimate.total_input_units <= guard.hard_input_limit_units);
        if capture.1.is_none() {
            assert_eq!(guard.hard_input_limit_units, 5_478);
        }
    }
    Ok(())
}

#[tokio::test]
async fn approval_frontier_keeps_verified_constraints() -> Result<()> {
    for history in [
        EarlierHistory::Frontier,
        EarlierHistory::RestartWithFrontier,
    ] {
        let capture = resume_with_history(Revocation::None, Some(100_000), history).await?;
        verify_ordinary_replay(&capture)?;
    }
    Ok(())
}

#[tokio::test]
async fn approval_frontier_rejects_damaged_projection() -> Result<()> {
    resume_with_history(
        Revocation::None,
        Some(100_000),
        EarlierHistory::CorruptedWhileWaiting,
    )
    .await?;
    resume_with_history(
        Revocation::None,
        Some(100_000),
        EarlierHistory::CheckpointCorruptedWhileWaiting,
    )
    .await?;
    Ok(())
}

#[tokio::test]
async fn readiness_does_not_infer_a_team_actor_from_a_session_id() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("runtime.db");
    migrate_approval_authority_v0200(&path).await?;
    let store = Arc::new(
        SqliteRuntimeStateStore::connect_v0200_fenced(
            &path,
            ApprovalTtlPolicy::new(600, 28800, 86400)?,
        )
        .await?,
    );
    let user = |name: &str| TeamUser {
        user_id: UserId(uuid::Uuid::new_v4()),
        display_name: name.into(),
        org_role: OrgRole::Member,
        enabled: true,
    };
    let a = user("A");
    let b = user("B");
    store.create_user(&a).await?;
    store.create_user(&b).await?;
    let actor = ActorContext::from_verified(&a, ExecutionOrigin::LocalInteractive);
    let workspace = Arc::new(WorkspaceService::new(
        store.clone(),
        temp.path().join("users"),
    )?);
    let session = workspace.create_session(&actor, None, None).await?;
    let capture = ApprovalCapture::default();
    let app = RuntimeBuilder::sqlite_defaults()
        .with_team_enforced(true)
        .with_team_model_max_output_tokens(32)
        .with_team_risk_policy_path(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../packaging/policies/team-risk-policy.toml"),
        )
        .with_database_url(format!("sqlite://{}", path.display()))
        .with_sqlite_runtime_state_store((*store).clone())
        .with_workspace_root(temp.path().join("users"))
        .with_session_workspace(workspace)
        .build_with_chat_model(capture.clone())
        .await?;
    let estimate = || async {
        let snapshot = app
            .get_readiness(zen_agent_app::ReadinessRequest {
                session_id: Some(session.session_id.0.to_string()),
                prompt_text: Some("orchidledger".into()),
                ..Default::default()
            })
            .await?;
        let check = snapshot
            .checks
            .iter()
            .find(|c| c.check_id == "prompt.context")
            .expect("prompt context");
        assert!(!check.evidence_json.contains("READINESS_PRIVATE_"));
        let value: serde_json::Value = serde_json::from_str(&check.evidence_json)?;
        Ok::<_, anyhow::Error>((
            value["memory_count"].as_u64().expect("memory count"),
            value["input_units"].as_u64().expect("input units"),
            snapshot.workspace_id != session.workspace_id,
            snapshot
                .checks
                .iter()
                .any(|c| c.reason_code == "readiness.foundation.session_not_found"),
        ))
    };
    let memory = |name: &str| {
        MemoryRecord::new_user(
            "orchidledger".into(),
            format!("orchidledger READINESS_PRIVATE_{name}"),
            OffsetDateTime::now_utc(),
        )
    };
    let initial = estimate().await?;
    assert_eq!(initial.0, 0);
    store
        .create_memory_for_owner(&b.user_id, memory("B"))
        .await?;
    let other = estimate().await?;
    store.create_memory(memory("LOCAL")).await?;
    let personal = estimate().await?;
    store
        .create_memory_for_owner(&a.user_id, memory("A"))
        .await?;
    let owner = estimate().await?;
    assert!(capture.0.lock().unwrap().is_empty());
    assert_eq!(initial, other, "another Team user changed the estimate");
    assert_eq!(
        initial, personal,
        "Personal memory changed the Team estimate"
    );
    assert_eq!(initial, owner, "a session id granted access to tenant data");
    assert!(initial.2, "private workspace disclosed");
    assert!(initial.3, "do not disclose whether the Team session exists");
    // A trusted reader can still resolve A and Personal independently.
    let allowed = store
        .list_context_memories_for_owner(
            &a.user_id,
            &session.workspace_id,
            Some(&session.session_id),
            None,
        )
        .await?;
    assert_eq!(allowed.len(), 1);
    assert!(allowed[0].content.ends_with("READINESS_PRIVATE_A"));
    let local = store
        .list_memories_for_context(&session.workspace_id, None)
        .await?;
    assert_eq!(local.len(), 1);
    assert!(local[0].content.ends_with("READINESS_PRIVATE_LOCAL"));

    // Diagnostics have no verified Team actor either, even if a Personal
    // process opens the same database.
    let personal = RuntimeBuilder::sqlite_defaults()
        .with_database_url(format!("sqlite://{}", path.display()))
        .with_sqlite_runtime_state_store((*store).clone())
        .with_workspace_root(temp.path().join("personal"))
        .build()
        .await?;
    let id = session.session_id.0.to_string();
    for result in [
        app.session().inspect_session(id.clone(), 0, 10).await,
        personal.session().inspect_session(id, 0, 10).await,
    ] {
        assert_eq!(
            result.err().map(|e| e.to_string()).as_deref(),
            Some("session not found")
        );
    }
    Ok(())
}

#[tokio::test]
async fn session_diagnostics_omit_prompt_but_leave_replay_intact() -> Result<()> {
    const PRIVATE: &str = "PROMPT_DIAGNOSTICS_PRIVATE_BODY";
    let app = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let id = app.session().start_session().await?.session_id;
    app.session()
        .submit_prompt(id.clone(), PRIVATE.to_owned())
        .await?;
    let diagnostics = app.session().inspect_session(id.clone(), 0, 100).await?;
    let prompt = diagnostics
        .runtime_events
        .iter()
        .find(|e| e.event_kind == "UserPromptSubmitted")
        .expect("prompt metadata");
    let task = diagnostics.latest_task.as_ref().expect("task metadata");
    assert_eq!(
        (
            prompt.payload_json.contains(PRIVATE),
            task.input_text.contains(PRIVATE),
            format!("{diagnostics:?}").contains(PRIVATE),
        ),
        (false, false, false)
    );
    let replay = app.session().list_runtime_events_after(id, 0).await?;
    assert!(replay
        .iter()
        .any(|e| e.event_kind == "UserPromptSubmitted" && e.payload_json.contains(PRIVATE)));
    Ok(())
}

#[tokio::test]
async fn resume_uses_session_owner() -> Result<()> {
    let capture = resume_ordinary_approval(Revocation::None, Some(100_000)).await?;
    verify_ordinary_replay(&capture)
}

#[tokio::test]
async fn resume_uses_default_window() -> Result<()> {
    let capture = resume_ordinary_approval(Revocation::None, None).await?;
    verify_ordinary_replay(&capture)
}

fn verify_ordinary_replay(capture: &ApprovalCapture) -> Result<()> {
    let requests = capture.0.lock().unwrap();
    assert_eq!(requests.len(), 2);
    let messages = &requests[1].messages;
    let calls = messages
        .iter()
        .enumerate()
        .filter(|(_, message)| message.role == ModelMessageRole::Assistant)
        .flat_map(|(index, message)| message.tool_calls.iter().map(move |call| (index, call)))
        .collect::<Vec<_>>();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].1.tool_call_id, "approved-call");
    assert_eq!(calls[0].1.tool_name, "native.shell.run");
    let results = messages
        .iter()
        .enumerate()
        .filter(|(_, message)| message.role == ModelMessageRole::Tool)
        .collect::<Vec<_>>();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].1.tool_call_id.as_deref(), Some("approved-call"));
    assert!(calls[0].0 < results[0].0);
    let body = messages
        .iter()
        .map(|message| message.content.as_str())
        .collect::<String>();
    assert!(body.contains("OWNER_A"));
    assert!(!body.contains("OWNER_B") && !body.contains("LOCAL_ONLY"));
    assert!(!body.contains("OTHER_SOURCE"));
    assert!(body.contains("PROFILE_A") && !body.contains("PROFILE_B"));
    assert!(body.contains("WORKSPACE TOOL RULES"));
    assert!(body.contains("RULE_A") && !body.contains("RULE_B"));
    assert!(!body.contains("RULE_SIBLING"));
    assert!(body.contains("EVIDENCE_CURRENT") && !body.contains("EVIDENCE_SIBLING"));
    assert!(body.contains("EVIDENCE_SESSION"));
    assert!(!body.contains("EVIDENCE_STALE"));
    Ok(())
}

#[tokio::test]
async fn resume_stops_when_owner_revoked_during_approved_tool() -> Result<()> {
    let capture = resume_ordinary_approval(Revocation::DuringTool, Some(100_000)).await?;
    assert_eq!(capture.0.lock().unwrap().len(), 1);
    Ok(())
}

#[tokio::test]
async fn resume_stops_when_governance_revoked_after_assembly() -> Result<()> {
    resume_ordinary_approval(Revocation::AfterAssembly, Some(100_000)).await?;
    Ok(())
}

#[tokio::test]
async fn team_execution_requires_current_owner_through_once_and_resume() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("authority.db");
    let migrated = migrate_approval_authority_v0200(&path).await?;
    let ttl = ApprovalTtlPolicy::new(600, 28800, 86400)?;
    let store = Arc::new(SqliteRuntimeStateStore::connect_v0200_fenced(&path, ttl.clone()).await?);
    let authority =
        Arc::new(SqliteApprovalAuthorityStore::connect_v0200_fenced(&path, ttl.clone()).await?);
    let mut actors = Vec::new();
    for (name, role) in [
        ("A", OrgRole::Member),
        ("B", OrgRole::Member),
        ("Admin", OrgRole::Admin),
    ] {
        let user = TeamUser {
            user_id: UserId(uuid::Uuid::new_v4()),
            display_name: name.into(),
            org_role: role,
            enabled: true,
        };
        store.create_user(&user).await?;
        actors.push(ActorContext::from_verified(
            &user,
            ExecutionOrigin::RemoteHttp,
        ));
    }
    // Ordinary and authority-first in-memory connections install the same identity schema.
    let volatile = SqliteRuntimeStateStore::connect_in_memory_with_authority(ttl.clone()).await?;
    drop(volatile);
    let normal = Arc::new(SqliteRuntimeStateStore::connect("sqlite::memory:").await?);
    let normal_user = TeamUser {
        user_id: UserId(uuid::Uuid::new_v4()),
        display_name: "normal".into(),
        org_role: OrgRole::Member,
        enabled: true,
    };
    normal.create_user(&normal_user).await?;
    let normal_actor = ActorContext::from_verified(&normal_user, ExecutionOrigin::RemoteHttp);
    let normal_session = WorkspaceService::new(normal.clone(), temp.path().join("normal"))?
        .create_session(&normal_actor, None, None)
        .await?;
    TeamExecutionService::new(normal, authority.clone())
        .create_task(&normal_actor, &normal_session.session_id, "normal".into())
        .await?;
    let a = &actors[0];
    let b = &actors[1];
    let admin = &actors[2];
    let ws = WorkspaceService::new(store.clone(), temp.path().join("users"))?;
    let session = ws.create_session(a, None, None).await?;
    let service = TeamExecutionService::new(store.clone(), authority.clone());
    let task = service
        .create_task(a, &session.session_id, "input".into())
        .await?;
    service.authorize_tool(a, &task).await?;
    assert!(service.authorize_tool(b, &task).await.is_err());
    assert!(service.authorize_tool(admin, &task).await.is_err());
    let mut forged = task.clone();
    forged.workspace_id = "foreign".into();
    assert!(service.authorize_tool(a, &forged).await.is_err());
    let now = OffsetDateTime::now_utc();
    let (mut request, mut binding) = policy_fixture(now, &session.authorization_root);
    request.task_id = task.task_id.clone();
    request.session_id = session.session_id.clone();
    request.turn_id = task.turn_id.clone();
    binding.workspace_id = session.workspace_id.clone();
    binding.working_directory = session.working_directory.clone();
    authority
        .create_policy_tool_request(request.clone(), binding)
        .await?;
    let command = DecideScopedApprovalCommand {
        trust_binding: None,
        trusted_actor: None,
        request_id: request.request_id.clone(),
        expected_updated_at: now,
        decision: ApprovalDecision::Approve,
        selected_scope: ApprovalScope::Once,
        actor: "forged-local".into(),
        note: "fixture".into(),
        ttl_policy: ttl.clone(),
        now: now + Duration::seconds(1),
    };
    assert!(authority
        .decide_scoped_request(command.clone())
        .await
        .is_err());
    assert!(service.decide(b, command.clone()).await.is_err());
    assert!(service.decide(admin, command.clone()).await.is_err());
    let decided = service.decide(a, command).await?;
    let DecideScopedApprovalOutcome::Resolved(approved) = decided else {
        panic!("not approved")
    };

    // The separate sandbox/process admission transaction needs the same actor.
    for actor in [None, Some(b.clone()), Some(admin.clone())] {
        assert!(authority
            .begin_execution_intent(BeginExecutionIntentCommand {
                trusted_actor: actor,
                authority: ExecutionAuthority::Once {
                    request_id: request.request_id.clone()
                },
                execution_id: request.requested_execution_id.clone(),
                effect_kind: ExecutionEffectKind::SandboxProcess,
                execution_plan_digest: request.execution_plan_digest.clone(),
                expected_grant_scope_digest: None,
                reusable_coverage: None,
                lease_nonce: LeaseNonce::parse("a".repeat(32))?,
                owner_token: LeaseOwnerToken::parse("b".repeat(32))?,
                expected_breaker_epoch: authority.load_effect_admission().await?.epoch,
                ttl_policy: ttl.clone(),
                now: now + Duration::seconds(2)
            })
            .await
            .is_err());
    }
    let consume = ConsumePolicyToolCommand {
        trusted_actor: None,
        request_id: request.request_id.clone(),
        expected_updated_at: approved.updated_at,
        expected_breaker_epoch: authority.load_effect_admission().await?.epoch,
        now: now + Duration::seconds(2),
    };
    assert!(service.consume(b, consume.clone()).await.is_err());
    assert!(service.consume(admin, consume.clone()).await.is_err());
    assert!(authority
        .consume_policy_tool_request(consume.clone())
        .await
        .is_err());
    assert!(matches!(
        service.consume(a, consume.clone()).await?,
        ConsumePolicyToolOutcome::Consumed(_)
    ));
    assert!(matches!(
        service.consume(a, consume).await?,
        ConsumePolicyToolOutcome::AlreadyConsumed
    ));
    assert_eq!(
        service.resume_actor(&task.task_id).await?.user_id(),
        a.user_id()
    );

    // A background claim carries a durable owner/project snapshot and rechecks the
    // target project's current membership at execution admission.
    let project = TeamProject {
        project_id: ProjectId(uuid::Uuid::new_v4()),
        name: "target".into(),
        enabled: true,
    };
    store.create_project(&project).await?;
    store
        .set_project_member(&project.project_id, &a.user_id(), ProjectRole::Developer)
        .await?;
    let workspace = Workspace {
        workspace_id: WorkspaceId(uuid::Uuid::new_v4().to_string()),
        owner_id: a.user_id(),
        project_id: Some(project.project_id),
        name: "target".into(),
        container_image: String::new(),
        is_default: false,
        archived: false,
    };
    store.create_workspace(&workspace).await?;
    let project_session = ws
        .create_session(a, Some(&workspace.workspace_id), None)
        .await?;
    let project_task = service
        .create_task(a, &project_session.session_id, "background".into())
        .await?;
    let job = BackgroundJobRecord {
        background_job_id: BackgroundJobId(uuid::Uuid::new_v4()),
        task_id: project_task.task_id.clone(),
        session_id: project_session.session_id.clone(),
        job_type: "echo".into(),
        payload_json: "{}".into(),
        due_at: now,
        lifecycle_state: BackgroundJobLifecycleState::Pending,
        output_json: None,
        last_error: None,
        created_at: now,
        updated_at: now,
        started_at: None,
        finished_at: None,
    };
    store.create_background_job(job.clone()).await?;
    let claim = store
        .claim_due_background_jobs(BackgroundJobClaimRequest {
            holder_id: "scheduler".into(),
            due_before: now,
            now,
            limit: 1,
            max_attempts: 3,
            lease_ttl: Duration::minutes(1),
            execution_timeout: Duration::minutes(5),
        })
        .await?
        .remove(0);
    store
        .remove_project_member(&project.project_id, &a.user_id())
        .await?;
    assert!(service.resume_actor(&project_task.task_id).await.is_err());
    assert!(service.authorize_tool(a, &project_task).await.is_err());
    assert_ne!(
        store
            .begin_background_job_execution(claim.claim.clone(), now)
            .await?,
        SchedulerMutationOutcome::Applied
    );
    store
        .set_project_member(&project.project_id, &a.user_id(), ProjectRole::Developer)
        .await?;
    assert!(service.resume_actor(&project_task.task_id).await.is_err());
    assert_ne!(
        store
            .begin_background_job_execution(claim.claim, now)
            .await?,
        SchedulerMutationOutcome::Applied
    );
    // Build old active authorizations before disabling A; startup must retire them
    // rather than filling their missing identity from the Task.
    let mut old_ids = Vec::new();
    for approved in [false, true] {
        let (mut old, mut binding) = policy_fixture(now, &session.authorization_root);
        old.task_id = task.task_id.clone();
        old.session_id = session.session_id.clone();
        old.turn_id = task.turn_id.clone();
        binding.workspace_id = session.workspace_id.clone();
        binding.working_directory = session.working_directory.clone();
        authority
            .create_policy_tool_request(old.clone(), binding)
            .await?;
        if approved {
            service
                .decide(
                    a,
                    DecideScopedApprovalCommand {
                        trust_binding: None,
                        trusted_actor: None,
                        request_id: old.request_id.clone(),
                        expected_updated_at: now,
                        decision: ApprovalDecision::Approve,
                        selected_scope: ApprovalScope::Once,
                        actor: "forged".into(),
                        note: "old".into(),
                        ttl_policy: ttl.clone(),
                        now: now + Duration::seconds(1),
                    },
                )
                .await?;
        }
        old_ids.push(old.request_id);
    }
    store.set_user_enabled(&a.user_id(), false).await?;
    assert!(service.resume_actor(&task.task_id).await.is_err());
    assert!(service.authorize_tool(a, &task).await.is_err());
    // Unowned pending/approved requests are invalidated; consumed audit history remains intact.
    let url = format!("sqlite://{}", migrated.database_path.display()).replace('\\', "/");
    let raw = sqlx::SqlitePool::connect(&url).await?;
    sqlx::query("UPDATE scoped_approval_requests_v1 SET owner_id=NULL WHERE request_id=?")
        .bind(request.request_id.to_string())
        .execute(&raw)
        .await?;

    for id in &old_ids {
        sqlx::query("UPDATE scoped_approval_requests_v1 SET owner_id=NULL WHERE request_id=?")
            .bind(id.to_string())
            .execute(&raw)
            .await?;
    }
    let snapshot: (String, String) =
        sqlx::query_as("SELECT owner_id,project_id FROM background_jobs WHERE background_job_id=?")
            .bind(job.background_job_id.0.to_string())
            .fetch_one(&raw)
            .await?;
    assert_eq!(
        snapshot,
        (a.user_id().0.to_string(), project.project_id.0.to_string())
    );
    drop(authority);
    drop(service);
    drop(store);
    let reopened = SqliteRuntimeStateStore::connect_v0200_fenced(&path, ttl.clone()).await?;
    let state: String = sqlx::query_scalar(
        "SELECT lifecycle_state FROM scoped_approval_requests_v1 WHERE request_id=?",
    )
    .bind(request.request_id.to_string())
    .fetch_one(&raw)
    .await?;
    assert_eq!(state, "CONSUMED");
    for id in old_ids {
        let state: (String, Option<String>) = sqlx::query_as(
            "SELECT lifecycle_state,owner_id FROM scoped_approval_requests_v1 WHERE request_id=?",
        )
        .bind(id.to_string())
        .fetch_one(&raw)
        .await?;
        assert_eq!(state, ("STALE".into(), None));
        let events:i64=sqlx::query_scalar("SELECT COUNT(*) FROM approval_audit_events_v1 WHERE request_id=? AND event_kind='STALE'").bind(id.to_string()).fetch_one(&raw).await?;
        assert_eq!(events, 1);
    }
    drop(reopened);
    Ok(())
}
fn security_digest(fill: char) -> SecurityDigest {
    SecurityDigest::parse(format!("sha256:{}", fill.to_string().repeat(64))).unwrap()
}

fn scoped_request_fixture(
    tool_name: &str,
    risk_classes: BTreeSet<RiskClass>,
    reason_codes: BTreeSet<String>,
    created_at: OffsetDateTime,
    expires_at: OffsetDateTime,
) -> ScopedApprovalRequestRecord {
    let call_identity = uuid::Uuid::new_v4();
    ScopedApprovalRequestRecord {
        trust_binding: None,
        request_id: ScopedApprovalRequestId::new(),
        requested_execution_id: ExecutionIdentity::new(),
        task_id: TaskId(uuid::Uuid::new_v4()),
        session_id: SessionId(uuid::Uuid::new_v4()),
        turn_id: format!("turn-{call_identity}"),
        tool_call_id: uuid::Uuid::new_v4().to_string(),
        origin: ExecutionOrigin::LocalInteractive,
        operator_routing_identity: "local-user".to_owned(),
        approver_route: zen_agent_domain::ApproverRoute::SelfApproval,
        target_project_id: None,
        tool_name: tool_name.to_owned(),
        tool_descriptor_digest: security_digest('a'),
        risk_classes,
        reason_codes,
        summary: zen_agent_domain::ApprovalPresentationV1::from_exact_binding(
            tool_name,
            &security_digest('b'),
            None,
        )
        .unwrap(),
        backend: BackendKind::BrokeredInProcess,
        execution_plan_digest: security_digest('b'),
        candidate_grant_scope_digest: None,
        candidate_grant_scope_json: None,
        requested_scope: ApprovalScope::Once,
        legal_scopes: [ApprovalScope::Once].into_iter().collect(),
        effective_scope: None,
        policy_revision: "policy-v1".to_owned(),
        state: ApprovalRequestLifecycle::Pending,
        expires_at,
        decision_actor: None,
        decision_note: None,
        created_at,
        updated_at: created_at,
    }
}

fn policy_fixture(
    now: OffsetDateTime,
    root: &Path,
) -> (ScopedApprovalRequestRecord, PolicyToolReplayInput) {
    let request = scoped_request_fixture(
        "native.fs.write",
        [RiskClass::WorkspaceWrite].into_iter().collect(),
        [POLICY_TOOL_ONCE_REASON_CODE.to_owned()]
            .into_iter()
            .collect(),
        now,
        now + Duration::minutes(10),
    );
    let binding = PolicyToolReplayInput {
        workspace_id: "workspace-1".to_owned(),
        authorization_root: root.to_path_buf(),
        working_directory: root.join("workspace"),
        sandbox_profile_name: "restricted".to_owned(),
        estimated_tool_units: 1,
        completion_mode: "tool_prompt".to_owned(),
        input_json: r#"{"content":"approved","path":"note.txt"}"#.to_owned(),
        provider_tool_call_id: Some(request.tool_call_id.clone()),
        web_binding_json: None,
        mcp_binding_json: None,
        policy_decision: None,
        mcp_approval_binding_digest: None,
        mcp_grant_binding_digest: None,
        mcp_mutation_scope: None,
        mcp_network_scope: None,
        mcp_risk_class: None,
        mcp_grant_expires_at: None,
        sealed_binding: None,
        continuation: None,
    };
    (request, binding)
}
