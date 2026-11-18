use super::*;
use async_trait::async_trait;
use std::sync::atomic::{AtomicUsize, Ordering};
use zen_agent_domain::*;
use zen_agent_ports::*;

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
