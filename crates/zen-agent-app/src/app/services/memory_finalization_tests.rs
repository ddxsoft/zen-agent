use super::*;
use crate::memory::workflow::deposition::MemoryDepositionProposalInput;
use async_trait::async_trait;
use std::sync::atomic::{AtomicUsize, Ordering};
use zen_agent_domain::*;
use zen_agent_ports::*;

#[test]
fn legacy_recall_tool_diagnostics_drop_query_terms() {
    let output = serde_json::json!({
        "state": "ok", "reason": "matched", "adapter_path": "fts",
        "summary": "results=1,scope=workspace,score=8,terms=private_query|another_word",
        "citations": [{
            "memory_id": "fixture", "scope": "workspace", "score": 8, "reason": "matched",
            "title": "private_title", "matched_terms": ["private_query"], "updated_at": "2027"
        }],
        "rendered_chars": 10, "candidate_count": 1, "scored_count": 1,
        "post_min_score_count": 1, "selected_count": 1
    })
    .to_string();
    let projected = project_recall_tool_diagnostics(&output).expect("legacy recall diagnostics");
    assert_eq!(projected.citation_count, 1);
    assert_eq!(
        projected.summary.as_deref(),
        Some("results=1,scope=workspace,score=8")
    );
    assert!(output.contains("private_query"));
}

#[test]
fn v024_t23_model_tool_diagnostics_are_metadata_only() {
    let text=serde_json::json!({"state":"ok","reason":"matched","content_trust":"untrusted_recalled_data",
        "entries":[{"excerpt":"DO_NOT_EXPOSE"}],"citations":[{"memory_id":"fixture"}],
        "selected_count":1,"candidate_count":2,"scored_count":2,"post_min_score_count":2,"rendered_chars":13}).to_string();
    let projected =
        project_recall_tool_diagnostics(&text).expect("model diagnostics must remain available");
    assert_eq!(projected.selected_count, 1);
    assert_eq!(projected.citation_count, 1);
    assert_eq!(projected.rendered_chars, 13);
    assert_eq!(projected.candidate_count, 2);
    assert!(projected.summary.is_none());
    assert!(!serde_json::to_string(&projected)
        .unwrap()
        .contains("DO_NOT_EXPOSE"));
}
#[derive(Default)]
struct CountingDeposition {
    quality_ready: bool,
    annotations: Vec<AcceptedMemoryImportance>,
    importance_lookup_calls: AtomicUsize,
}

#[async_trait]
impl MemoryDepositionStorePort for CountingDeposition {
    async fn persist_memory_deposition_candidate(
        &self,
        candidate: MemoryDepositionCandidate,
    ) -> Result<MemoryDepositionCandidate> {
        Ok(candidate)
    }

    async fn get_memory_deposition_candidate_by_duplicate_key(
        &self,
        _duplicate_key: &str,
    ) -> Result<Option<MemoryDepositionCandidate>> {
        Ok(None)
    }

    async fn list_latest_memory_deposition_candidates(
        &self,
        _workspace_id: &str,
        _limit: u32,
    ) -> Result<Vec<MemoryDepositionCandidate>> {
        Ok(Vec::new())
    }

    async fn list_accepted_memory_importance(
        &self,
        _workspace_id: &str,
        _memory_ids: &[MemoryId],
    ) -> Result<Vec<AcceptedMemoryImportance>> {
        self.importance_lookup_calls.fetch_add(1, Ordering::SeqCst);
        Ok(self.annotations.clone())
    }

    async fn persist_memory_importance_record(
        &self,
        record: MemoryImportanceRecord,
    ) -> Result<MemoryImportanceRecord> {
        Ok(record)
    }

    async fn review_memory_importance_tag(
        &self,
        _workspace_id: &str,
        _memory_id: &MemoryId,
        _review_state: MemoryImportanceReviewState,
        _operator_note: Option<String>,
        _now: OffsetDateTime,
    ) -> Result<Option<MemoryImportanceRecord>> {
        Ok(None)
    }

    async fn list_committed_memory_importance_tags(
        &self,
        _workspace_id: &str,
        _memory_ids: &[MemoryId],
    ) -> Result<Vec<CommittedMemoryImportance>> {
        self.importance_lookup_calls.fetch_add(1, Ordering::SeqCst);
        Ok(Vec::new())
    }

    async fn list_latest_memory_importance_records(
        &self,
        _workspace_id: &str,
        _limit: u32,
    ) -> Result<Vec<MemoryImportanceRecord>> {
        Ok(Vec::new())
    }

    async fn list_accepted_workspace_tool_rule_memory_ids(
        &self,
        _workspace_id: &str,
        _limit: usize,
    ) -> Result<Vec<MemoryId>> {
        Ok(Vec::new())
    }

    async fn persist_memory_deposition_run(
        &self,
        run: MemoryDepositionRunSummary,
    ) -> Result<MemoryDepositionRunSummary> {
        Ok(run)
    }

    async fn list_latest_memory_deposition_runs(
        &self,
        _workspace_id: &str,
        _limit: u32,
    ) -> Result<Vec<MemoryDepositionRunSummary>> {
        Ok(Vec::new())
    }

    async fn count_committed_memory_importance_tags(&self, _workspace_id: &str) -> Result<u32> {
        Ok(if self.quality_ready { 10 } else { 0 })
    }

    async fn count_deposition_candidates_by_state(
        &self,
        _workspace_id: &str,
        _since: OffsetDateTime,
        _until: OffsetDateTime,
    ) -> Result<MemoryDepositionStateCounts> {
        Ok(MemoryDepositionStateCounts {
            accepted_write_count: u32::from(self.quality_ready),
            ..Default::default()
        })
    }
}

#[test]
fn v024_t23_model_has_no_second_importance_producer() -> Result<()> {
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(|| -> Result<()> {
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .thread_stack_size(16 * 1024 * 1024)
                .build()?
                .block_on(Box::pin(async {
                    let dir = tempfile::tempdir()?;
                    let store = Arc::new(
                        zen_agent_adapters::SqliteRuntimeStateStore::connect_v0200_fenced(
                            &dir.path().join("state.db"),
                            ApprovalTtlPolicy::new(600, 28800, 86400)?,
                        )
                        .await?,
                    );
                    let app = crate::RuntimeBuilder::sqlite_defaults()
                        .with_database_url(
                            format!("sqlite://{}", dir.path().join("state.db").display())
                                .replace('\\', "/"),
                        )
                        .with_sqlite_runtime_state_store((*store).clone())
                        .with_workspace_root(dir.path().join("workspace"))
                        .build()
                        .await?;
                    for id in [1, 2] {
                        let mut record = MemoryRecord::new_user(
                            "P314".into(),
                            "P314 same fact".into(),
                            OffsetDateTime::UNIX_EPOCH,
                        );
                        record.memory_id = MemoryId(Uuid::from_u128(id));
                        store.create_memory(record).await?;
                    }
                    let session = app.session().start_session().await?;
                    let mut service = app.architecture().memory_service().clone();
                    let deposition = Arc::new(CountingDeposition {
                        annotations: vec![AcceptedMemoryImportance {
                            memory_id: MemoryId(Uuid::from_u128(2)),
                            scope: MemoryScope::User,
                            importance_signal: MemoryImportanceSignal::ExplicitUserEdict,
                        }],
                        ..Default::default()
                    });
                    service.deps.deposition = deposition.clone();
                    let canonical = service
                        .deps
                        .sessions
                        .authorize_memory_session(
                            &SessionId(Uuid::parse_str(&session.session_id)?),
                            None,
                        )
                        .await?;
                    let context =
                        crate::app::contracts::TrustedModelRecallContext::after_authorization(
                            canonical, None, true,
                        )?;
                    let outcome = service
                        .recall_memory_for_model(
                            context,
                            crate::memory::workflow::on_demand_recall::ModelMemoryRecallArgs {
                                query_text: "P314".into(),
                                scopes: vec!["USER".into()],
                                limit: 1,
                                min_score: None,
                                external_scope: None,
                                char_budget: 4096,
                            },
                        )
                        .await?;
                    assert_eq!(
                        deposition.importance_lookup_calls.load(Ordering::SeqCst),
                        0,
                        "the consumer must not run another importance producer"
                    );
                    assert_eq!(outcome.results.len(), 1);
                    assert_eq!(
                        outcome.results[0].record.memory_id,
                        MemoryId(Uuid::from_u128(1)),
                        "a second, changed importance snapshot must not reorder finalized results"
                    );
                    assert_eq!(outcome.diagnostics.selected_count, 1);
                    Ok(())
                }))
        })?
        .join()
        .expect("count observer panicked")
}

#[derive(Default)]
struct CountingMemoryStore {
    create_calls: AtomicUsize,
    fail_create: bool,
    stored: std::sync::Mutex<Vec<MemoryRecord>>,
}

#[async_trait]
impl MemoryStorePort for CountingMemoryStore {
    async fn create_memory(&self, record: MemoryRecord) -> Result<MemoryRecord> {
        self.create_calls.fetch_add(1, Ordering::SeqCst);
        if self.fail_create {
            anyhow::bail!("memory.store.injected_failure");
        }
        self.stored.lock().unwrap().push(record.clone());
        Ok(record)
    }

    async fn get_memory(&self, memory_id: &MemoryId) -> Result<Option<MemoryRecord>> {
        Ok(self
            .stored
            .lock()
            .unwrap()
            .iter()
            .find(|record| &record.memory_id == memory_id)
            .cloned())
    }

    async fn update_memory(&self, record: MemoryRecord) -> Result<MemoryRecord> {
        Ok(record)
    }

    async fn load_fts_recall_channel(
        &self,
        _request: RecallChannelRequest,
    ) -> Result<RecallChannelBatch> {
        anyhow::bail!("unused in unit test")
    }

    async fn load_keyword_recall_channel(
        &self,
        _request: RecallChannelRequest,
    ) -> Result<RecallChannelBatch> {
        anyhow::bail!("unused in unit test")
    }

    async fn resolve_recall_records(
        &self,
        _query: &MemoryRecallQuery,
        _identities: &[MemoryIdentity],
    ) -> Result<Vec<MemoryRecord>> {
        Ok(Vec::new())
    }

    async fn recall_memories_for_context(
        &self,
        _query: MemoryRecallQuery,
    ) -> Result<Vec<MemoryRecallResult>> {
        Ok(Vec::new())
    }

    async fn recall_memories_for_context_with_diagnostics(
        &self,
        _query: MemoryRecallQuery,
    ) -> Result<MemoryRecallOutcome> {
        anyhow::bail!("unused in unit test")
    }

    async fn list_memories_for_context(
        &self,
        _workspace_id: &str,
        _session_id: Option<&SessionId>,
    ) -> Result<Vec<MemoryRecord>> {
        Ok(Vec::new())
    }

    async fn list_memory_quality_recall_events(
        &self,
        _workspace_id: &str,
        _since: OffsetDateTime,
        _until: OffsetDateTime,
        _limit: u32,
    ) -> Result<Vec<MemoryQualityRecallEvent>> {
        Ok(Vec::new())
    }

    async fn count_committed_memories(&self, _workspace_id: &str) -> Result<u32> {
        Ok(0)
    }
}

#[derive(Default)]
struct CountingWriteDeposition {
    persist_importance_calls: AtomicUsize,
    persist_candidate_calls: AtomicUsize,
    admit_calls: AtomicUsize,
}

#[async_trait]
impl MemoryDepositionStorePort for CountingWriteDeposition {
    async fn persist_memory_deposition_candidate(
        &self,
        candidate: MemoryDepositionCandidate,
    ) -> Result<MemoryDepositionCandidate> {
        self.persist_candidate_calls.fetch_add(1, Ordering::SeqCst);
        Ok(candidate)
    }

    async fn admit_memory_deposition(
        &self,
        admission: MemoryDepositionAdmission,
    ) -> Result<MemoryDepositionAdmissionReceipt> {
        self.admit_calls.fetch_add(1, Ordering::SeqCst);
        Ok(MemoryDepositionAdmissionReceipt {
            candidate: admission.candidate,
            inserted: true,
        })
    }

    async fn get_memory_deposition_candidate_by_duplicate_key(
        &self,
        _duplicate_key: &str,
    ) -> Result<Option<MemoryDepositionCandidate>> {
        Ok(None)
    }

    async fn list_latest_memory_deposition_candidates(
        &self,
        _workspace_id: &str,
        _limit: u32,
    ) -> Result<Vec<MemoryDepositionCandidate>> {
        Ok(Vec::new())
    }

    async fn list_accepted_memory_importance(
        &self,
        _workspace_id: &str,
        _memory_ids: &[MemoryId],
    ) -> Result<Vec<AcceptedMemoryImportance>> {
        Ok(Vec::new())
    }

    async fn persist_memory_importance_record(
        &self,
        record: MemoryImportanceRecord,
    ) -> Result<MemoryImportanceRecord> {
        self.persist_importance_calls.fetch_add(1, Ordering::SeqCst);
        Ok(record)
    }

    async fn review_memory_importance_tag(
        &self,
        _workspace_id: &str,
        _memory_id: &MemoryId,
        _review_state: MemoryImportanceReviewState,
        _operator_note: Option<String>,
        _now: OffsetDateTime,
    ) -> Result<Option<MemoryImportanceRecord>> {
        Ok(None)
    }

    async fn list_committed_memory_importance_tags(
        &self,
        _workspace_id: &str,
        _memory_ids: &[MemoryId],
    ) -> Result<Vec<CommittedMemoryImportance>> {
        Ok(Vec::new())
    }

    async fn list_latest_memory_importance_records(
        &self,
        _workspace_id: &str,
        _limit: u32,
    ) -> Result<Vec<MemoryImportanceRecord>> {
        Ok(Vec::new())
    }

    async fn list_accepted_workspace_tool_rule_memory_ids(
        &self,
        _workspace_id: &str,
        _limit: usize,
    ) -> Result<Vec<MemoryId>> {
        Ok(Vec::new())
    }

    async fn persist_memory_deposition_run(
        &self,
        run: MemoryDepositionRunSummary,
    ) -> Result<MemoryDepositionRunSummary> {
        Ok(run)
    }

    async fn list_latest_memory_deposition_runs(
        &self,
        _workspace_id: &str,
        _limit: u32,
    ) -> Result<Vec<MemoryDepositionRunSummary>> {
        Ok(Vec::new())
    }

    async fn count_committed_memory_importance_tags(&self, _workspace_id: &str) -> Result<u32> {
        Ok(0)
    }

    async fn count_deposition_candidates_by_state(
        &self,
        _workspace_id: &str,
        _since: OffsetDateTime,
        _until: OffsetDateTime,
    ) -> Result<MemoryDepositionStateCounts> {
        Ok(MemoryDepositionStateCounts::default())
    }
}

#[test]
fn memory_remember_user_memory_invokes_store_once_and_propagates_error() -> Result<()> {
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(|| -> Result<()> {
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .thread_stack_size(16 * 1024 * 1024)
                .build()?
                .block_on(Box::pin(async {
                    let app = crate::build_sqlite_zen_agent_app().await?;
                    let mut service = app.architecture().memory_service().clone();

                    let ok_store = Arc::new(CountingMemoryStore::default());
                    service.deps.memories = ok_store.clone();
                    let facade = crate::memory::service::MemoryAppService::new(&service);
                    let snapshot = facade
                        .remember_user_memory("Title".into(), "Body".into())
                        .await?;
                    assert_eq!(snapshot.title, "Title");
                    assert_eq!(ok_store.create_calls.load(Ordering::SeqCst), 1);

                    let failing_store = Arc::new(CountingMemoryStore {
                        fail_create: true,
                        ..Default::default()
                    });
                    service.deps.memories = failing_store.clone();
                    let facade = crate::memory::service::MemoryAppService::new(&service);
                    let err = facade
                        .remember_user_memory("Title".into(), "Body".into())
                        .await
                        .expect_err("store error must propagate");
                    assert!(err.to_string().contains("memory.store.injected_failure"));
                    assert_eq!(failing_store.create_calls.load(Ordering::SeqCst), 1);
                    Ok(())
                }))
        })?
        .join()
        .expect("memory write test panicked")
}

#[test]
fn memory_recall_isolates_external_scopes_and_includes_unscoped_preferences() -> Result<()> {
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(|| -> Result<()> {
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .thread_stack_size(16 * 1024 * 1024)
                .build()?
                .block_on(Box::pin(async {
                    let dir = tempfile::tempdir()?;
                    let app = crate::RuntimeBuilder::sqlite_defaults()
                        .with_database_url(
                            format!("sqlite://{}", dir.path().join("state.db").display())
                                .replace('\\', "/"),
                        )
                        .with_workspace_root(dir.path().join("workspace"))
                        .build()
                        .await?;
                    let session = app.session().start_session().await?;
                    let service = app.architecture().memory_service().clone();
                    let workspace_id = session.workspace_id.clone();

                    let unscoped = service
                        .remember_workspace_memory_with_metadata(
                            workspace_id.clone(),
                            "Unscoped preference".into(),
                            "scopeisolationtoken preference".into(),
                            MemoryAuthorityLevel::AdvisoryPreference,
                            None,
                        )
                        .await?;
                    let project_a = service
                        .remember_workspace_memory_with_metadata(
                            workspace_id.clone(),
                            "Project alpha snapshot".into(),
                            "scopeisolationtoken alpha".into(),
                            MemoryAuthorityLevel::VerifiedSnapshot,
                            Some("project:a".into()),
                        )
                        .await?;
                    let project_b = service
                        .remember_workspace_memory_with_metadata(
                            workspace_id.clone(),
                            "Project beta snapshot".into(),
                            "scopeisolationtoken beta".into(),
                            MemoryAuthorityLevel::VerifiedSnapshot,
                            Some("project:b".into()),
                        )
                        .await?;
                    assert!(service
                        .remember_workspace_memory_with_metadata(
                            workspace_id.clone(),
                            "Invalid scope".into(),
                            "scopeisolationtoken invalid".into(),
                            MemoryAuthorityLevel::VerifiedSnapshot,
                            Some("../escape".into()),
                        )
                        .await
                        .is_err());

                    let recall = |external_scope: Option<String>| {
                        let service = service.clone();
                        let workspace_id = workspace_id.clone();
                        let session_id = session.session_id.clone();
                        async move {
                            service
                                .recall_memory_on_demand(MemoryOnDemandRecallInput {
                                    workspace_id,
                                    session_id: Some(session_id),
                                    query_text: "scopeisolationtoken".into(),
                                    scopes: vec!["WORKSPACE".into()],
                                    limit: 10,
                                    min_score: Some(1),
                                    char_budget: 4096,
                                    external_scope,
                                })
                                .await
                        }
                    };

                    let scoped = recall(Some("project:a".into())).await?;
                    let mut scoped_ids: Vec<String> = scoped
                        .citations
                        .iter()
                        .map(|citation| citation.memory_id.clone())
                        .collect();
                    scoped_ids.sort();
                    let mut expected_a = vec![
                        unscoped.memory_id.clone(),
                        project_a.memory_id.clone(),
                    ];
                    expected_a.sort();
                    assert_eq!(scoped_ids, expected_a);
                    assert!(!scoped_ids.contains(&project_b.memory_id));

                    let unscoped_only = recall(None).await?;
                    let unscoped_ids: Vec<String> = unscoped_only
                        .citations
                        .iter()
                        .map(|citation| citation.memory_id.clone())
                        .collect();
                    assert_eq!(unscoped_ids, vec![unscoped.memory_id.clone()]);
                    assert!(!unscoped_ids.contains(&project_a.memory_id));
                    assert!(!unscoped_ids.contains(&project_b.memory_id));

                    let other_project = recall(Some("project:b".into())).await?;
                    let mut expected_b = vec![
                        unscoped.memory_id.clone(),
                        project_b.memory_id.clone(),
                    ];
                    expected_b.sort();
                    let mut other_ids: Vec<String> = other_project
                        .citations
                        .iter()
                        .map(|citation| citation.memory_id.clone())
                        .collect();
                    other_ids.sort();
                    assert_eq!(other_ids, expected_b);
                    assert!(!other_ids.contains(&project_a.memory_id));
                    Ok(())
                }))
        })?
        .join()
        .expect("memory external scope isolation test panicked")
}

#[test]
fn memory_importance_workspace_mismatch_denies_without_side_effects() -> Result<()> {
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(|| -> Result<()> {
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .thread_stack_size(16 * 1024 * 1024)
                .build()?
                .block_on(Box::pin(async {
                    let app = crate::build_sqlite_zen_agent_app().await?;
                    let mut service = app.architecture().memory_service().clone();
                    let store = Arc::new(CountingMemoryStore::default());
                    let record = MemoryRecord::new_workspace(
                        "ws-alpha".into(),
                        "Decision".into(),
                        "Keep alpha".into(),
                        OffsetDateTime::UNIX_EPOCH,
                    );
                    let memory_id = record.memory_id.0.to_string();
                    store.create_memory(record).await?;
                    let deposition = Arc::new(CountingWriteDeposition::default());
                    service.deps.memories = store;
                    service.deps.deposition = deposition.clone();

                    let err = service
                        .propose_memory_importance_tag(
                            "ws-beta".into(),
                            memory_id,
                            MemoryImportanceSignal::ExplicitUserEdict,
                        )
                        .await
                        .expect_err("workspace mismatch must deny");
                    assert!(err.to_string().contains("memory workspace mismatch"));
                    assert_eq!(
                        deposition.persist_importance_calls.load(Ordering::SeqCst),
                        0,
                        "denied importance proposal must not persist"
                    );
                    Ok(())
                }))
        })?
        .join()
        .expect("importance denial test panicked")
}

#[test]
fn memory_deposition_disabled_policy_skips_without_persistence() -> Result<()> {
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(|| -> Result<()> {
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .thread_stack_size(16 * 1024 * 1024)
                .build()?
                .block_on(Box::pin(async {
                    let app = crate::build_sqlite_zen_agent_app().await?;
                    let mut service = app.architecture().memory_service().clone();
                    service.deps.deposition_policy.enabled = false;
                    let deposition = Arc::new(CountingWriteDeposition::default());
                    service.deps.deposition = deposition.clone();

                    let candidate = service
                        .propose_memory_deposition_candidate(MemoryDepositionProposalInput {
                            workspace_id: "default".into(),
                            scope: MemoryScope::Workspace,
                            signal: MemoryImportanceSignal::StableWorkspaceDecision,
                            rule_sub_key: None,
                            title: "Disabled policy".into(),
                            content: "Must skip without DB writes".into(),
                            confidence_label: "high".into(),
                            source_event_ids: vec!["evt-1".into()],
                            source_sequence_start: Some(1),
                            source_sequence_end: Some(1),
                        })
                        .await?;
                    assert_eq!(candidate.state, MemoryDepositionState::Skipped);
                    assert_eq!(
                        candidate.skip_reason,
                        Some(MemoryDepositionSkipReason::PolicyDisabled)
                    );
                    assert_eq!(deposition.admit_calls.load(Ordering::SeqCst), 0);
                    assert_eq!(deposition.persist_candidate_calls.load(Ordering::SeqCst), 0);
                    Ok(())
                }))
        })?
        .join()
        .expect("deposition disabled test panicked")
}

#[test]
fn memory_domain_has_no_runtime_architecture_pass_through_forwarders() -> Result<()> {
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let composition_src = std::fs::read_to_string(
        manifest_dir.join("src/app/composition/extensions_memory_task_tool.rs"),
    )?;
    for forbidden in [
        "async fn remember_user_memory(",
        "async fn remember_workspace_memory(",
        "async fn remember_session_memory(",
        "async fn list_memory_evidence_for_session(",
        "async fn list_memory_evidence_for_goal(",
        "async fn list_memory_evidence_for_workspace(",
        "async fn ingest_memory_evidence_for_test(",
        "async fn ingest_memory_evidence_from_source(",
        "async fn link_memory_evidence_chunk_to_goal_memory(",
        "async fn attempt_session_memory_write_for_test(",
    ] {
        assert!(
            !composition_src.contains(forbidden),
            "RuntimeArchitecture must not retain memory pass-through: {forbidden}"
        );
    }

    let stewardship_boundary =
        std::fs::read_to_string(manifest_dir.join("src/app/boundaries/stewardship.rs"))?;
    assert!(
        !stewardship_boundary.contains("RuntimeArchitecture::link_memory_evidence_chunk_to_goal_memory"),
        "stewardship boundary must call memory_service() directly"
    );

    let memory_root = std::fs::read_to_string(manifest_dir.join("src/app/services/memory.rs"))?;
    for forbidden in [
        "async fn commit_memory_importance_for_test(",
        "async fn propose_memory_importance_tag_for_test(",
        "async fn reject_memory_importance_for_test(",
        "async fn propose_memory_deposition_for_test(",
    ] {
        assert!(
            !memory_root.contains(forbidden),
            "MemoryService must not retain redundant internal _for_test forwarder: {forbidden}"
        );
    }

    for submodule in [
        "src/app/services/memory/importance.rs",
        "src/app/services/memory/deposition.rs",
        "src/app/services/memory/recall.rs",
        "src/app/services/memory/diagnostics.rs",
    ] {
        let path = manifest_dir.join(submodule);
        let src = std::fs::read_to_string(&path)
            .unwrap_or_else(|err| panic!("expected split submodule {}: {err}", path.display()));
        for forbidden in [
            "embedding",
            "vector_schema",
            "query_vector",
            "vector_candidates",
        ] {
            assert!(
                !src.contains(forbidden),
                "{submodule} must keep vector/embedding isolation: {forbidden}"
            );
        }
    }
    Ok(())
}
