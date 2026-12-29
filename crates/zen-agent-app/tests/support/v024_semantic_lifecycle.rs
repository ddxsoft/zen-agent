use super::*;
use zen_agent_app::{execute_recall_fusion, RuntimeBuilder, RuntimeSemanticMemoryDeps};

async fn index_for(
    f: &Fixture,
    store: Arc<SqliteRuntimeStateStore>,
    embedding: Arc<EmbeddingFixture>,
    enabled: bool,
) -> Result<Arc<SemanticMemoryIndex>> {
    let index = Arc::new(SemanticMemoryIndex::new(
        store.clone(),
        store.clone(),
        embedding.clone(),
        SemanticRecallPolicy {
            enabled,
            calibration: SemanticCalibration {
                identity_digest: embedding.identity().fingerprint(),
                revision: 3,
                knots: vec![(0, 0), (500_000, 0), (1_000_000, 1000)],
            },
        },
    )?);
    let _runtime = RuntimeBuilder::sqlite_defaults()
        .with_database_url(
            format!("sqlite://{}", f._dir.path().join("state.db").display()).replace('\\', "/"),
        )
        .with_sqlite_runtime_state_store((*store).clone())
        .with_workspace_root(f._dir.path().join("workspace"))
        .with_session_workspace(Arc::new(zen_agent_app::workspace::WorkspaceService::new(
            store.clone(),
            f._dir.path().join("workspace"),
        )?))
        .with_team_enforced(true)
        .with_team_risk_policy_path(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../packaging/policies/team-risk-policy.toml"),
        )
        .with_semantic_memory_deps(
            RuntimeSemanticMemoryDeps::new(index.clone(), store, 0)
                .with_query_boundary(false, Some("local-lifecycle-fixture".into())),
        )
        .build()
        .await?;
    Ok(index)
}

async fn stage(store: &SqliteRuntimeStateStore, build: &SemanticBuild) -> Result<()> {
    let page = store.source_page(build, None, 128).await?;
    assert!(page.next_cursor.is_none());
    let vectors = page
        .rows
        .iter()
        .map(|source| {
            let mut vector = vec![0.; 384];
            vector[0] = 1.;
            SemanticVectorRow {
                memory_id: source.memory.memory_id.clone(),
                chunk_no: 0,
                source_revision: source.source_revision,
                source_digest: source.source_digest.clone(),
                start_byte: 0,
                end_byte: source.memory.content.len() as u32,
                vector,
            }
        })
        .collect::<Vec<_>>();
    store.stage_vectors(build, &vectors).await
}

async fn hit_ids(
    index: &SemanticMemoryIndex,
    q: &MemoryRecallQuery,
) -> Result<BTreeSet<uuid::Uuid>> {
    Ok(index
        .query_memory_vector_candidates(q.clone(), &local_vector_query_context())
        .await?
        .into_iter()
        .map(|hit| hit.memory_id.0)
        .collect())
}

#[tokio::test]
async fn v024_t33_generation_fault_and_restart_matrix() -> Result<()> {
    let f = setup().await?;
    let q = query(f.owners[1], vec![MemoryScope::Workspace]);
    let other = query(f.owners[2], vec![MemoryScope::Workspace]);
    rebuild(&f.index, &q).await?;
    rebuild(&f.index, &other).await?;
    let expected = f
        .records
        .iter()
        .filter(|(owner, record)| *owner == q.owner_id && record.scope == MemoryScope::Workspace)
        .map(|(_, record)| record.memory_id.0)
        .collect::<BTreeSet<_>>();
    assert_eq!(hit_ids(&f.index, &q).await?, expected);
    let partition = parts(&q)?[0].clone();
    let original = f.store.active(&partition).await?.unwrap();
    let other_generation = f
        .store
        .active(&parts(&other)?[0])
        .await?
        .unwrap()
        .build
        .generation;

    // Simulate process loss after staging, before publication.
    let abandoned = f
        .store
        .begin_build(&partition, f.embedding.identity(), 1)
        .await?;
    stage(&f.store, &abandoned).await?;
    let reopened = Arc::new(
        SqliteRuntimeStateStore::connect_v0200_fenced(
            &f._dir.path().join("state.db"),
            ApprovalTtlPolicy::new(600, 28800, 86400)?,
        )
        .await?,
    );
    assert_eq!(reopened.recover_staging().await?, 1);
    assert!(reopened.publish(&abandoned).await.is_err());
    assert_eq!(
        reopened.active(&partition).await?.unwrap().build.generation,
        original.build.generation
    );
    let reopened_index = index_for(&f, reopened.clone(), f.embedding.clone(), true).await?;
    assert_eq!(hit_ids(&reopened_index, &q).await?, expected);

    // A committed fact change invalidates both the staged and old generation.
    let pending = reopened
        .begin_build(&partition, f.embedding.identity(), 0)
        .await?;
    stage(&reopened, &pending).await?;
    let raw = sqlx::SqlitePool::connect(
        &format!(
            "sqlite://{}",
            f._dir
                .path()
                .join("state.db/runtime-v0200.sqlite3")
                .display()
        )
        .replace('\\', "/"),
    )
    .await?;
    let affected = sqlx::query(
        "UPDATE memories SET content=content || ' updated' WHERE memory_id=? AND owner_id=?",
    )
    .bind(expected.first().unwrap().to_string())
    .bind(q.owner_id.0.to_string())
    .execute(&raw)
    .await?;
    assert_eq!(affected.rows_affected(), 1);
    raw.close().await;
    assert_eq!(
        reopened.publish(&pending).await?,
        SemanticPublish::SourceChanged
    );
    f.embedding.requests.lock().unwrap().clear();
    assert!(hit_ids(&reopened_index, &q).await.is_err());
    assert!(f.embedding.requests.lock().unwrap().is_empty());
    rebuild(&reopened_index, &q).await?;
    assert_eq!(hit_ids(&reopened_index, &q).await?, expected);

    // Same partition with a different valid embedding identity must rebuild.
    let mut identity = f.embedding.identity.clone();
    identity.weights_sha256 = "c".repeat(64);
    let replacement = Arc::new(EmbeddingFixture {
        identity,
        requests: Mutex::new(vec![]),
        healthy: AtomicBool::new(true),
    });
    let replacement_index = index_for(&f, reopened.clone(), replacement.clone(), true).await?;
    assert!(hit_ids(&replacement_index, &q).await.is_err());
    assert!(replacement.requests.lock().unwrap().is_empty());
    rebuild(&replacement_index, &q).await?;
    assert_eq!(hit_ids(&replacement_index, &q).await?, expected);

    // Explicit retirement invalidates old reads and cannot grant a new lease.
    let active = reopened.active(&partition).await?.unwrap();
    let lease = reopened.lease_active(&active).await?;
    assert_eq!(delete(&replacement_index, &q).await?, 2);
    assert!(reopened.lease_active(&active).await.is_err());
    assert!(reopened.cleanup_inactive().await? <= 500);
    assert!(reopened.vector_page(&lease, None, 128).await.is_err());
    reopened
        .release_lease(lease.lease_id.as_ref().unwrap())
        .await?;
    assert!(reopened.vector_page(&lease, None, 128).await.is_err());
    assert!(hit_ids(&replacement_index, &q).await.is_err());
    assert_eq!(
        reopened
            .active(&parts(&other)?[0])
            .await?
            .unwrap()
            .build
            .generation,
        other_generation
    );
    rebuild(&replacement_index, &q).await?;
    assert_eq!(hit_ids(&replacement_index, &q).await?, expected);
    println!("lifecycle: recovered staging; source/identity fences; lease retirement; rebuilt owner-only hits={}", expected.len());
    Ok(())
}

#[tokio::test]
async fn v024_t33_lexical_fallback_keeps_authorization() -> Result<()> {
    for mode in ["disabled", "unavailable", "incomplete"] {
        let f = setup().await?;
        let actor = ActorContext::from_verified(
            &TeamUser {
                user_id: f.owners[1],
                display_name: "fallback owner".into(),
                org_role: OrgRole::Member,
                enabled: true,
            },
            ExecutionOrigin::RemoteHttp,
        );
        let workspace = zen_agent_app::workspace::WorkspaceService::new(
            f.store.clone(),
            f._dir.path().join("users"),
        )?;
        let session = workspace.create_session(&actor, None, None).await?;
        let retrieval = zen_agent_app::team_retrieval::TeamRetrievalService::new(f.store.clone());
        let own = retrieval
            .create_memory(
                &actor,
                &session.session_id,
                MemoryRecord::new_workspace(
                    session.workspace_id.clone(),
                    "target".into(),
                    "target workspace fact: P314".into(),
                    OffsetDateTime::now_utc(),
                ),
            )
            .await?;
        let foreign = f
            .store
            .create_memory_for_owner(
                &f.owners[2],
                MemoryRecord::new_workspace(
                    session.workspace_id.clone(),
                    "target".into(),
                    "target workspace fact: FOREIGN".into(),
                    OffsetDateTime::now_utc(),
                ),
            )
            .await?;
        let owner = retrieval
            .owner(&actor, &session.session_id, "memory", "memory")
            .await?;
        let mut q = query(owner.user_id, vec![MemoryScope::Workspace]);
        q.workspace_id = owner.workspace_id;
        q.session_id = Some(session.session_id.clone());
        assert!(retrieval
            .get_memory(&actor, &session.session_id, &foreign.memory_id)
            .await?
            .is_none());
        let index = index_for(&f, f.store.clone(), f.embedding.clone(), mode != "disabled").await?;
        if mode == "unavailable" {
            f.embedding.healthy.store(false, Ordering::SeqCst);
        }
        f.embedding.requests.lock().unwrap().clear();
        let fused = execute_recall_fusion(
            f.store.as_ref(),
            Some(index.as_ref()),
            q.clone(),
            true,
            &local_vector_query_context(),
        )
        .await;
        assert!(!fused.authorization_denied);
        let vector = fused
            .channel_batches
            .iter()
            .find(|b| b.channel == RecallChannel::Vector)
            .unwrap();
        assert!(vector.degraded_reason.is_some(), "{mode}");
        let expected = BTreeSet::from([own.memory_id.0]);
        assert_eq!(
            fused
                .candidates
                .iter()
                .map(|c| c.identity.0 .0)
                .collect::<BTreeSet<_>>(),
            expected
        );
        assert!(fused
            .candidates
            .iter()
            .all(|c| c.record.content.contains("target workspace fact")));
        assert!(f.embedding.requests.lock().unwrap().is_empty());

        // The real Team entry reauthorizes the same cached actor/session.
        // Fusion consumes a previously trusted query; it is not the auth boundary.
        f.store.set_user_enabled(&q.owner_id, false).await?;
        let denied = retrieval
            .recall(&actor, &session.session_id, "target", 5)
            .await
            .unwrap_err();
        assert_eq!(denied.to_string(), "team.resource.denied", "{mode}");
        assert!(f.embedding.requests.lock().unwrap().is_empty());
        println!("lexical fallback {mode}: exact owner fact=P314, foreign excluded, revoked actor denied");
    }
    Ok(())
}
