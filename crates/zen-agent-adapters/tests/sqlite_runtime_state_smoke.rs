use anyhow::Result;
use std::path::PathBuf;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    InstallReviewDecision, RemoteCatalogEntryKind, RemoteCatalogEntryManifestSnapshot,
    RemoteCatalogEntryState, RemoteRegistryInstallReviewRecord, RemoteRegistryRefreshEvidence,
    RemoteRegistryStagedInstallProposal, RemoteRegistryTransport, RuntimeEventId, RuntimeEventKind,
    RuntimeEventRecord, SessionId, SessionLifecycleState, SessionRecord,
};
use zen_agent_ports::{RuntimeEventStorePort, SessionStorePort};

#[tokio::test]
async fn sqlite_store_sets_busy_timeout_for_writer_contention() -> Result<()> {
    let store =
        SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("busy_timeout_pragma")).await?;
    let busy_timeout_ms = store.busy_timeout_ms().await?;
    assert!(
        busy_timeout_ms >= 30_000,
        "expected busy_timeout >= 30s for concurrent writers, got {busy_timeout_ms}ms"
    );
    Ok(())
}

#[tokio::test]
async fn sqlite_shared_store_pool_can_append_events_under_contention() -> Result<()> {
    use zen_agent_ports::RuntimeEventStorePort;

    // Prefer a single shared pool (service wiring). Parallel writers on one pool
    // must not surface SQLITE_BUSY under busy_timeout.
    let store =
        SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("shared_pool_contention"))
            .await?;
    let session = make_idle_session();
    store.create_session(session.clone()).await?;

    let mut tasks = Vec::new();
    for i in 0..16 {
        let store = store.clone();
        let session = session.clone();
        tasks.push(tokio::spawn(async move {
            store
                .append_event(make_session_started_event(&session, i + 1))
                .await
        }));
    }
    for task in tasks {
        task.await??;
    }

    let events = store.list_session_events(&session.session_id).await?;
    assert_eq!(events.len(), 16);
    Ok(())
}

#[tokio::test]
async fn sqlite_store_persists_session_and_initial_event_across_reopen() -> Result<()> {
    let db_url = temp_sqlite_database_url("runtime_state");

    let first = SqliteRuntimeStateStore::connect(&db_url).await?;
    let session = make_idle_session();
    first.create_session(session.clone()).await?;
    first
        .append_event(make_session_started_event(&session, 1))
        .await?;
    drop(first);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let loaded = reopened.get_session(&session.session_id).await?;
    let events = reopened.list_session_events(&session.session_id).await?;

    assert!(loaded.is_some());
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].event_kind, RuntimeEventKind::SessionStarted);
    Ok(())
}

#[tokio::test]
async fn sqlite_store_updates_persisted_session_lifecycle_across_reopen() -> Result<()> {
    let db_url = temp_sqlite_database_url("runtime_state_update");

    let first = SqliteRuntimeStateStore::connect(&db_url).await?;
    let mut session = make_idle_session();
    first.create_session(session.clone()).await?;
    session.lifecycle_state = SessionLifecycleState::Interrupted;
    session.updated_at = OffsetDateTime::now_utc();
    first.update_session(session.clone()).await?;
    drop(first);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let loaded = reopened
        .get_session(&session.session_id)
        .await?
        .expect("session should persist");

    assert_eq!(loaded.lifecycle_state, SessionLifecycleState::Interrupted);
    Ok(())
}

#[tokio::test]
async fn sqlite_stores_remote_registry_evidence_refresh() -> Result<()> {
    use zen_agent_ports::{RemoteRegistryEvidenceQuery, RemoteRegistryEvidenceStorePort};

    let store =
        SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("remote-registry-evidence"))
            .await?;
    let evidence = fake_remote_registry_refresh_evidence();

    store
        .record_remote_registry_refresh_evidence(evidence.clone())
        .await?;
    let latest = store
        .latest_remote_registry_refresh_evidence("registry.docs")
        .await?
        .expect("latest evidence");
    let listed = store
        .list_remote_registry_refresh_evidence(RemoteRegistryEvidenceQuery {
            registry_id: Some("registry.docs".to_owned()),
            limit: 10,
        })
        .await?;

    assert_eq!(latest.evidence_id, evidence.evidence_id);
    assert_eq!(listed.len(), 1);
    assert!(!serde_json::to_string(&latest)?.contains("sk-live-secret"));
    Ok(())
}

#[tokio::test]
async fn sqlite_stores_remote_registry_reviews_and_staged_proposals() -> Result<()> {
    use zen_agent_ports::{
        RemoteRegistryReviewQuery, RemoteRegistryReviewStorePort, RemoteRegistryStagedProposalQuery,
    };

    let store =
        SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("remote-registry-review"))
            .await?;
    let review = fake_remote_registry_install_review();
    let proposal = fake_remote_registry_staged_proposal(&review);

    store
        .record_remote_registry_install_review(review.clone())
        .await?;
    store
        .record_remote_registry_staged_proposal(proposal.clone())
        .await?;

    let loaded = store
        .get_remote_registry_install_review(&review.review_id)
        .await?
        .expect("review");
    let reviews = store
        .list_remote_registry_install_reviews(RemoteRegistryReviewQuery {
            registry_id: Some(review.registry_id.clone()),
            entry_id: Some(review.entry_id.clone()),
            decision: Some("pending".to_owned()),
            limit: 10,
        })
        .await?;
    let proposals = store
        .list_remote_registry_staged_proposals(RemoteRegistryStagedProposalQuery {
            registry_id: Some(proposal.registry_id.clone()),
            entry_id: None,
            state: Some("staged".to_owned()),
            limit: 10,
        })
        .await?;

    assert_eq!(loaded.review_id, review.review_id);
    assert_eq!(reviews.len(), 1);
    assert_eq!(proposals.len(), 1);
    assert!(!serde_json::to_string(&(loaded, proposals))?.contains("sk-live-secret"));
    Ok(())
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", Uuid::new_v4()));
    sqlite_url_from_path(path)
}

fn sqlite_url_from_path(path: PathBuf) -> String {
    let normalized = path.to_string_lossy().replace('\\', "/");
    format!("sqlite://{normalized}")
}

fn make_idle_session() -> SessionRecord {
    let now = OffsetDateTime::now_utc();
    SessionRecord {
        owner_id: zen_agent_domain::UserId::local_single_user(),
        project_id: None,
        repository_binding_id: None,
        repository_binding_version: None,
        base_sha: None,
        head_branch: None,
        session_id: SessionId(Uuid::new_v4()),
        workspace_id: "default".to_owned(),
        authorization_root: std::env::temp_dir(),
        working_directory: std::env::temp_dir(),
        lifecycle_state: SessionLifecycleState::Idle,
        created_at: now,
        updated_at: now,
    }
}

fn make_session_started_event(session: &SessionRecord, sequence_no: i64) -> RuntimeEventRecord {
    RuntimeEventRecord {
        event_id: RuntimeEventId(Uuid::new_v4()),
        session_id: session.session_id.clone(),
        sequence_no,
        event_kind: RuntimeEventKind::SessionStarted,
        payload_json: "{}".to_owned(),
        recorded_at: OffsetDateTime::now_utc(),
    }
}

fn fake_remote_registry_refresh_evidence() -> RemoteRegistryRefreshEvidence {
    RemoteRegistryRefreshEvidence {
        evidence_id: "evidence.registry.docs.1".to_owned(),
        registry_id: "registry.docs".to_owned(),
        transport: RemoteRegistryTransport::Http,
        index_url_summary: "https://registry.example.test".to_owned(),
        trust_policy_ref: Some("trust.registry.docs".to_owned()),
        credential_refs: vec!["credential.registry.docs".to_owned()],
        network_egress_allowed: true,
        request_timeout_secs: 10,
        max_index_bytes: 512 * 1024,
        index_digest_algorithm: "sha256".to_owned(),
        index_digest: "abcdef".repeat(10),
        entry_count: 1,
        blocked_entry_count: 0,
        degraded_entry_count: 0,
        reason_code: "remote_registry.refresh.succeeded".to_owned(),
        redaction_marker: "names_only".to_owned(),
        refreshed_at: "2026-05-26T00:00:00Z".to_owned(),
        entries: vec![RemoteCatalogEntryManifestSnapshot {
            entry_id: "skill.docs-search".to_owned(),
            kind: RemoteCatalogEntryKind::SkillPackage,
            state: RemoteCatalogEntryState::ReviewRequired,
            name: "Docs Search".to_owned(),
            summary: "Search documentation.".to_owned(),
            publisher: "docs-team".to_owned(),
            publisher_url: None,
            provenance_url: None,
            source_url: None,
            version: "1.0.0".to_owned(),
            digest_algorithm: "sha256".to_owned(),
            digest: "0123456789abcdef".repeat(4),
            license: "MIT".to_owned(),
            capability_declarations: vec!["prompt_context".to_owned()],
            required_credentials: vec!["credential.registry.docs".to_owned()],
            required_transports: vec!["http".to_owned()],
            declared_tools: vec![],
            declared_resources: vec![],
            declared_sandbox_profile: Some("workspace_read".to_owned()),
            declared_approval_requirement: Some("operator_review".to_owned()),
            declared_budget_hint: Some("low".to_owned()),
            compatibility: vec!["zen-agent>=0.7.2".to_owned()],
            reason_code: "remote_registry.entry.review_required".to_owned(),
            created_at: Some("2026-05-26T00:00:00Z".to_owned()),
            updated_at: Some("2026-05-26T00:00:00Z".to_owned()),
        }],
    }
}

fn fake_remote_registry_install_review() -> RemoteRegistryInstallReviewRecord {
    RemoteRegistryInstallReviewRecord {
        review_id: "review.registry.docs.1".to_owned(),
        registry_id: "registry.docs".to_owned(),
        entry_id: "skill.docs-search".to_owned(),
        entry_kind: "skill_package".to_owned(),
        entry_name: "Docs Search".to_owned(),
        entry_version: "1.0.0".to_owned(),
        entry_digest_algorithm: "sha256".to_owned(),
        entry_digest: "0123456789abcdef".repeat(4),
        decision: InstallReviewDecision::Pending,
        target_kind: "skill_package.import_candidate".to_owned(),
        target_summary: "stage inactive skill package import candidate".to_owned(),
        reviewed_by: None,
        review_note: None,
        reason_code: "remote_registry.review.pending".to_owned(),
        created_at: "2026-05-26T00:00:00Z".to_owned(),
        decided_at: None,
        expires_at: Some("2026-05-27T00:00:00Z".to_owned()),
        redaction_marker: "names_only".to_owned(),
    }
}

fn fake_remote_registry_staged_proposal(
    review: &RemoteRegistryInstallReviewRecord,
) -> RemoteRegistryStagedInstallProposal {
    RemoteRegistryStagedInstallProposal {
        proposal_id: "proposal.registry.docs.1".to_owned(),
        review_id: review.review_id.clone(),
        registry_id: review.registry_id.clone(),
        entry_id: review.entry_id.clone(),
        source_digest_algorithm: review.entry_digest_algorithm.clone(),
        source_digest: review.entry_digest.clone(),
        target_kind: review.target_kind.clone(),
        target_summary: review.target_summary.clone(),
        state: "staged".to_owned(),
        next_action: "Inspect and consume through a future explicit local import workflow."
            .to_owned(),
        created_at: "2026-05-26T00:00:00Z".to_owned(),
        redaction_marker: "names_only".to_owned(),
    }
}
