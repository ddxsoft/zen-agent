use anyhow::Result;
use serde_json::{json, Value};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_app::{RuntimeBuilder, ZenAgentApp};
use zen_agent_domain::*;
use zen_agent_ports::{
    BackgroundJobStorePort, MemoryEvidenceStorePort, SessionStorePort, TaskStorePort,
};

struct Fixture {
    _dir: tempfile::TempDir,
    app: ZenAgentApp,
    store: SqliteRuntimeStateStore,
    task: TaskRecord,
}

impl Fixture {
    async fn new() -> Result<Self> {
        let dir = tempfile::tempdir()?;
        let state = dir.path().join("state");
        let store = SqliteRuntimeStateStore::connect_v0200_fenced(
            &state,
            ApprovalTtlPolicy::new(600, 28800, 86400)?,
        )
        .await?;
        let app = RuntimeBuilder::sqlite_defaults()
            .with_database_url(format!("sqlite://{}", state.display()))
            .with_sqlite_runtime_state_store(store.clone())
            .with_workspace_root(dir.path().join("workspace"))
            .build()
            .await?;
        let session = app.session().start_session().await?;
        let reply = app
            .session()
            .submit_prompt(session.session_id, "T53 synthetic source".into())
            .await?;
        let mut task = store
            .get_task(&TaskId(Uuid::parse_str(&reply.task_id)?))
            .await?
            .unwrap();
        // Model a live approval wait. Optional derivations must never finish/fail this task.
        task.lifecycle_state = TaskLifecycleState::WaitingApproval;
        store.update_task(task.clone()).await?;
        Ok(Self {
            _dir: dir,
            app,
            store,
            task,
        })
    }

    async fn chunk(&self, number: u32, text: &str) -> Result<MemoryEvidenceChunk> {
        let now = OffsetDateTime::now_utc();
        let chunk = MemoryEvidenceChunk::new(
            MemoryEvidenceChunkId(format!("mev:{number:064x}")),
            self.task.workspace_id.clone(),
            text,
            number,
            80,
            MemoryEvidenceLifecycleState::Admitted,
            MemoryEvidenceReviewState::Accepted,
            MemoryEvidenceProvenance {
                source_kind: MemoryEvidenceSourceKind::Manual,
                source_identity: format!("t53:{number}"),
                source_session_id: Some(self.task.session_id.clone()),
                source_task_id: Some(self.task.task_id.clone()),
                source_goal_id: None,
                source_tool_call_id: None,
                source_channel_id: None,
                source_runtime_event_id: None,
                captured_at: now,
                normalization_version: "t53-v1".into(),
            },
            now,
        )?;
        self.save_chunk(chunk.clone()).await?;
        Ok(chunk)
    }

    async fn save_chunk(&self, chunk: MemoryEvidenceChunk) -> Result<()> {
        self.store
            .ingest_memory_evidence(MemoryEvidenceIngestBatch {
                workspace_id: chunk.workspace_id.clone(),
                chunks: vec![chunk],
                source_links: vec![],
                created_at: OffsetDateTime::now_utc(),
            })
            .await?;
        Ok(())
    }

    async fn job(&self, kind: &str, payload: String) -> Result<BackgroundJobRecord> {
        let now = OffsetDateTime::now_utc();
        self.store
            .create_background_job(BackgroundJobRecord {
                background_job_id: BackgroundJobId(Uuid::new_v4()),
                task_id: self.task.task_id.clone(),
                session_id: self.task.session_id.clone(),
                job_type: kind.into(),
                payload_json: payload,
                due_at: now,
                lifecycle_state: BackgroundJobLifecycleState::Pending,
                output_json: None,
                last_error: None,
                created_at: now,
                updated_at: now,
                started_at: None,
                finished_at: None,
            })
            .await
    }

    async fn run(&self) -> Result<()> {
        self.app
            .task()
            .run_due_background_jobs_once(OffsetDateTime::now_utc() + time::Duration::seconds(1))
            .await?;
        Ok(())
    }

    async fn result(&self, job: &BackgroundJobRecord) -> Result<BackgroundJobRecord> {
        Ok(self
            .store
            .get_background_job(&job.background_job_id)
            .await?
            .unwrap())
    }

    async fn assert_parent_untouched(&self) -> Result<()> {
        assert_eq!(
            self.store
                .get_task(&self.task.task_id)
                .await?
                .unwrap()
                .lifecycle_state,
            TaskLifecycleState::WaitingApproval
        );
        Ok(())
    }
}

fn payload(ids: &[String]) -> String {
    json!({"schema_version":"v0.5.3-m3-job-v1","chunk_ids":ids}).to_string()
}

#[tokio::test]
async fn v024_t53_summary_has_readable_bounded_source_artifact() -> Result<()> {
    let fixture = Fixture::new().await?;
    let one = fixture
        .chunk(
            1,
            "Decision: retain the original snapshot and preserve new writes.",
        )
        .await?;
    let two = fixture
        .chunk(
            2,
            &format!("UTF8 evidence {} TAIL_MUST_BE_TRIMMED", "界🧭".repeat(240)),
        )
        .await?;
    let ids = vec![one.chunk_id.0.clone(), two.chunk_id.0.clone()];
    let job = fixture
        .job("memory_evidence.summary", payload(&ids))
        .await?;
    fixture.run().await?;
    let result = fixture.result(&job).await?;
    assert_eq!(
        result.lifecycle_state,
        BackgroundJobLifecycleState::Succeeded
    );
    let raw = result.output_json.unwrap();
    assert!(raw.len() <= 8192);
    let output: Value = serde_json::from_str(&raw)?;
    assert_eq!(output["status"], "generated");
    assert_eq!(output["content_trust"], "untrusted_memory_evidence");
    let summary = output["summary"]
        .as_str()
        .expect("a readable derived artifact, not a processed marker");
    assert!(summary.contains("retain the original snapshot"));
    assert!(summary.contains("UTF8 evidence 界🧭"));
    assert!(!summary.contains("TAIL_MUST_BE_TRIMMED"));
    assert_eq!(output["included_chunk_ids"], json!(ids));
    for entry in output["entries"].as_array().unwrap() {
        assert_eq!(entry["source_task_id"], fixture.task.task_id.0.to_string());
        assert_eq!(
            entry["source_session_id"],
            fixture.task.session_id.0.to_string()
        );
    }
    assert_eq!(
        fixture
            .store
            .get_memory_evidence_chunk(&one.chunk_id)
            .await?
            .unwrap(),
        one
    );
    assert_eq!(
        fixture
            .store
            .get_memory_evidence_chunk(&two.chunk_id)
            .await?
            .unwrap(),
        two
    );
    fixture.assert_parent_untouched().await
}

#[tokio::test]
async fn v024_t53_rescore_never_reports_fake_success() -> Result<()> {
    let fixture = Fixture::new().await?;
    let chunk = fixture
        .chunk(1, "Rescore must not silently change this score.")
        .await?;
    let job = fixture
        .job(
            "memory_evidence.rescore",
            payload(&[chunk.chunk_id.0.clone()]),
        )
        .await?;
    fixture.run().await?;
    let result = fixture.result(&job).await?;
    assert_eq!(result.lifecycle_state, BackgroundJobLifecycleState::Failed);
    assert!(result
        .last_error
        .as_deref()
        .unwrap_or("")
        .contains("memory.derivation.rescore.unsupported"));
    assert!(result.output_json.is_none());
    assert_eq!(
        fixture
            .store
            .get_memory_evidence_chunk(&chunk.chunk_id)
            .await?
            .unwrap(),
        chunk
    );
    fixture.assert_parent_untouched().await
}

#[tokio::test]
async fn v024_t53_derivation_revalidates_chunk_scope_and_review_state() -> Result<()> {
    let fixture = Fixture::new().await?;
    let allowed = fixture.chunk(1, "ALLOWED_EVIDENCE").await?;
    let revoked = fixture.chunk(2, "REVOKED_BODY").await?;
    let pending = fixture.chunk(3, "PENDING_REVIEW_BODY").await?;
    let rejected = fixture.chunk(4, "REJECTED_BODY").await?;
    let mut ids = vec![
        allowed.chunk_id.0.clone(),
        revoked.chunk_id.0.clone(),
        pending.chunk_id.0.clone(),
        rejected.chunk_id.0.clone(),
    ];
    for (number, mode) in [
        (5, "workspace"),
        (6, "owner"),
        (7, "project"),
        (8, "task"),
        (9, "unbound"),
    ] {
        let mut chunk = allowed.clone();
        chunk.chunk_id = MemoryEvidenceChunkId(format!("mev:{number:064x}"));
        chunk.normalized_content = format!("FOREIGN_{mode}_BODY");
        chunk.content_byte_count = chunk.normalized_content.len();
        chunk.provenance.source_identity = format!("foreign:{mode}");
        match mode {
            "workspace" => chunk.workspace_id = "another-workspace".into(),
            "owner" | "project" => {
                let mut session = fixture
                    .store
                    .get_session(&fixture.task.session_id)
                    .await?
                    .unwrap();
                session.session_id = SessionId(Uuid::new_v4());
                if mode == "owner" {
                    session.owner_id = UserId(Uuid::new_v4());
                } else {
                    session.project_id = Some(ProjectId(Uuid::new_v4()));
                }
                chunk.provenance.source_session_id = Some(session.session_id.clone());
                fixture.store.create_session(session).await?;
            }
            "task" => chunk.provenance.source_task_id = Some(TaskId(Uuid::new_v4())),
            _ => chunk.provenance.source_session_id = None,
        }
        ids.push(chunk.chunk_id.0.clone());
        fixture.save_chunk(chunk).await?;
    }
    ids.push("mev:missing".into());
    let job = fixture
        .job("memory_evidence.summary", payload(&ids))
        .await?;
    // These were admitted when the job was queued, then revoked or awaiting review at execution.
    for (chunk, lifecycle, review) in [
        (
            &revoked,
            MemoryEvidenceLifecycleState::Dropped,
            MemoryEvidenceReviewState::Accepted,
        ),
        (
            &pending,
            MemoryEvidenceLifecycleState::Admitted,
            MemoryEvidenceReviewState::PendingReview,
        ),
        (
            &rejected,
            MemoryEvidenceLifecycleState::Admitted,
            MemoryEvidenceReviewState::Rejected,
        ),
    ] {
        fixture
            .store
            .update_memory_evidence_lifecycle(
                &chunk.chunk_id,
                lifecycle,
                review,
                Some("T53 test".into()),
            )
            .await?;
    }
    fixture.run().await?;
    let result = fixture.result(&job).await?;
    assert_eq!(
        result.lifecycle_state,
        BackgroundJobLifecycleState::Succeeded
    );
    let raw = result.output_json.unwrap();
    let output: Value = serde_json::from_str(&raw)?;
    assert_eq!(output["included_chunk_ids"], json!([allowed.chunk_id.0]));
    assert_eq!(output["excluded_count"], 9);
    for forbidden in [
        "REVOKED_BODY",
        "PENDING_REVIEW_BODY",
        "REJECTED_BODY",
        "FOREIGN_",
    ] {
        assert!(!raw.contains(forbidden));
    }
    assert_eq!(output["excluded_chunks"].as_array().unwrap().len(), 9);
    fixture.assert_parent_untouched().await
}

#[tokio::test]
async fn v024_t53_summary_budget_trims_whole_entries_and_references() -> Result<()> {
    let fixture = Fixture::new().await?;
    let mut ids = vec![];
    for index in 1..=12 {
        let chunk = fixture
            .chunk(
                index,
                &format!("Evidence {index}: {}", "界🧭\"\\\u{0000}".repeat(200)),
            )
            .await?;
        ids.push(chunk.chunk_id.0);
    }
    let job = fixture
        .job("memory_evidence.summary", payload(&ids))
        .await?;
    fixture.run().await?;
    let raw = fixture.result(&job).await?.output_json.unwrap();
    assert!(
        raw.len() <= 8192,
        "complete UTF-8 JSON must fit its byte budget"
    );
    let output: Value = serde_json::from_str(&raw)?;
    let entries = output["entries"].as_array().unwrap();
    let included = output["included_chunk_ids"].as_array().unwrap();
    assert!(!entries.is_empty() && entries.len() <= 8);
    assert_eq!(entries.len(), included.len());
    assert_eq!(
        output["excluded_count"].as_u64().unwrap(),
        12 - entries.len() as u64
    );
    assert!(
        output["excluded_reason_counts"]["output_budget"]
            .as_u64()
            .unwrap_or(0)
            > 0
    );
    let summary = output["summary"].as_str().unwrap();
    for (entry, reference) in entries.iter().zip(included) {
        assert_eq!(&entry["chunk_id"], reference);
        assert!(summary.contains(reference.as_str().unwrap()));
    }
    for id in ids {
        if !included.contains(&json!(id)) {
            assert!(!summary.contains(&id));
        }
    }
    fixture.assert_parent_untouched().await
}

#[tokio::test]
async fn v024_t53_invalid_or_empty_payload_does_not_block_following_work() -> Result<()> {
    let fixture = Fixture::new().await?;
    let chunk = fixture.chunk(1, "GOOD_AFTER_BAD_INPUT").await?;
    let mut jobs = vec![];
    for bad in [
        "{broken SECRET314".into(), payload(&[]), payload(&["mev:missing".into()]),
        json!({"schema_version":"wrong","chunk_ids":[chunk.chunk_id.0]}).to_string(),
        json!({"schema_version":"v0.5.3-m3-job-v1","chunk_ids":[chunk.chunk_id.0],"raw_transcript":"SECRET314"}).to_string(),
        payload(&(0..65).map(|i| format!("mev:{i}")).collect::<Vec<_>>()),
    ] { jobs.push(fixture.job("memory_evidence.summary", bad).await?); }
    let good = fixture
        .job("memory_evidence.summary", payload(&[chunk.chunk_id.0]))
        .await?;
    fixture.run().await?;
    for job in jobs {
        let result = fixture.result(&job).await?;
        assert_eq!(result.lifecycle_state, BackgroundJobLifecycleState::Failed);
        assert!(result.output_json.is_none());
        assert!(!result.last_error.unwrap_or_default().contains("SECRET314"));
    }
    let result = fixture.result(&good).await?;
    assert_eq!(
        result.lifecycle_state,
        BackgroundJobLifecycleState::Succeeded
    );
    assert!(result.output_json.unwrap().contains("GOOD_AFTER_BAD_INPUT"));
    fixture.assert_parent_untouched().await
}

#[tokio::test]
async fn v024_t53_producer_records_unsupported_rescore_without_queueing() -> Result<()> {
    let app = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_memory_aware()
        .await?;
    let session = app.session().start_session().await?;
    let reply = app
        .session()
        .submit_prompt(session.session_id, "use a tool to echo hello".into())
        .await?;
    let jobs = app.task().list_task_background_jobs(reply.task_id).await?;
    let rescore = jobs
        .iter()
        .find(|job| job.job_type == "memory_evidence.rescore")
        .unwrap();
    assert_eq!(rescore.lifecycle_state, "FAILED");
    assert!(rescore.output_json.is_none());
    let summary = jobs
        .iter()
        .find(|job| job.job_type == "memory_evidence.summary")
        .unwrap();
    assert_eq!(summary.lifecycle_state, "PENDING");
    assert!(rescore.payload_json.contains("mev:"));
    assert!(!rescore.payload_json.contains("hello world"));
    Ok(())
}
