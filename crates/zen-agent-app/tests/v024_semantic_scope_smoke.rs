use anyhow::Result;
use async_trait::async_trait;
use std::{
    collections::BTreeSet,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Instant,
};
use time::OffsetDateTime;
use tokio_util::sync::CancellationToken;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_app::{SemanticMemoryIndex, SemanticRecallPolicy};
use zen_agent_domain::*;
use zen_agent_ports::*;

struct EmbeddingFixture {
    identity: EmbeddingIdentity,
    requests: Mutex<Vec<EmbeddingRequest>>,
    healthy: AtomicBool,
}
#[async_trait]
impl EmbeddingPort for EmbeddingFixture {
    fn identity(&self) -> &EmbeddingIdentity {
        &self.identity
    }
    fn is_available(&self) -> bool {
        self.healthy.load(Ordering::SeqCst)
    }
    fn metered_input_token_limit(&self) -> Option<u32> {
        Some(32)
    }
    fn chunk_passage(&self, text: &str) -> Result<Vec<EmbeddingChunk>> {
        Ok(vec![EmbeddingChunk {
            text: text.into(),
            start_byte: 0,
            end_byte: text.len() as u32,
        }])
    }
    async fn embed(
        &self,
        req: EmbeddingRequest,
        _: Instant,
        _: CancellationToken,
    ) -> Result<EmbeddingBatch> {
        self.requests.lock().unwrap().push(req.clone());
        Ok(EmbeddingBatch {
            identity: self.identity.clone(),
            vectors: req
                .texts
                .iter()
                .map(|_| {
                    let mut v = vec![0.; 384];
                    v[0] = 1.;
                    v
                })
                .collect(),
        })
    }
    async fn shutdown(&self, _: Instant) -> Result<()> {
        Ok(())
    }
}
struct Fixture {
    _dir: tempfile::TempDir,
    store: Arc<SqliteRuntimeStateStore>,
    index: Arc<SemanticMemoryIndex>,
    owners: [UserId; 3],
    records: Vec<(UserId, MemoryRecord)>,
    embedding: Arc<EmbeddingFixture>,
}
async fn setup() -> Result<Fixture> {
    let dir = tempfile::tempdir()?;
    let store = Arc::new(
        SqliteRuntimeStateStore::connect_v0200_fenced(
            &dir.path().join("state.db"),
            ApprovalTtlPolicy::new(600, 28800, 86400)?,
        )
        .await?,
    );
    let embedding = Arc::new(EmbeddingFixture {
        identity: EmbeddingIdentity {
            model_id: "scope-fixture".into(),
            model_revision: "a".repeat(40),
            weights_sha256: "a".repeat(64),
            tokenizer_sha256: "b".repeat(64),
            dimensions: 384,
            preprocessing_revision: 1,
            chunk_revision: 1,
            pooling_revision: 1,
            runtime_revision: "fixture-1".into(),
        },
        requests: Mutex::new(vec![]),
        healthy: AtomicBool::new(true),
    });
    let calibration = SemanticCalibration {
        identity_digest: embedding.identity().fingerprint(),
        revision: 3,
        knots: vec![(0, 0), (500_000, 0), (1_000_000, 1000)],
    };
    let index = Arc::new(SemanticMemoryIndex::new(
        store.clone(),
        store.clone(),
        embedding.clone(),
        SemanticRecallPolicy {
            enabled: true,
            calibration,
        },
    )?);
    let owners = [
        UserId::local_single_user(),
        UserId(uuid::Uuid::new_v4()),
        UserId(uuid::Uuid::new_v4()),
    ];
    let mut records = vec![];
    for owner in owners {
        if owner != UserId::local_single_user() {
            store
                .create_user(&TeamUser {
                    user_id: owner,
                    display_name: "scope fixture".into(),
                    org_role: OrgRole::Member,
                    enabled: true,
                })
                .await?;
        }
        for scope in [
            MemoryScope::User,
            MemoryScope::Workspace,
            MemoryScope::Workspace,
        ] {
            let record = if scope == MemoryScope::User {
                MemoryRecord::new_user(
                    "target".into(),
                    "target user fact".into(),
                    OffsetDateTime::UNIX_EPOCH,
                )
            } else {
                MemoryRecord::new_workspace(
                    "shared".into(),
                    "target".into(),
                    "target workspace fact".into(),
                    OffsetDateTime::UNIX_EPOCH,
                )
            };
            let stored = if owner == UserId::local_single_user() {
                store.create_memory(record).await?
            } else {
                store.create_memory_for_owner(&owner, record).await?
            };
            records.push((owner, stored));
        }
    }
    let _runtime = zen_agent_app::RuntimeBuilder::sqlite_defaults()
        .with_database_url(
            format!("sqlite://{}", dir.path().join("state.db").display()).replace('\\', "/"),
        )
        .with_sqlite_runtime_state_store((*store).clone())
        .with_workspace_root(dir.path().join("workspace"))
        .with_session_workspace(Arc::new(zen_agent_app::workspace::WorkspaceService::new(
            store.clone(),
            dir.path().join("workspace"),
        )?))
        .with_team_enforced(true)
        .with_team_risk_policy_path(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../packaging/policies/team-risk-policy.toml"),
        )
        .with_semantic_memory_deps(
            zen_agent_app::RuntimeSemanticMemoryDeps::new(index.clone(), store.clone(), 0)
                .with_query_boundary(false, Some("local-fixture".into())),
        )
        .build()
        .await?;
    Ok(Fixture {
        _dir: dir,
        store,
        index,
        owners,
        records,
        embedding,
    })
}
fn query(owner: UserId, scopes: Vec<MemoryScope>) -> MemoryRecallQuery {
    MemoryRecallQuery {
        owner_id: owner,
        workspace_id: "shared".into(),
        session_id: None,
        scopes,
        external_scope: None,
        prompt: "target".into(),
        limit: 20,
        char_budget: 8192,
        min_score: Some(1),
        now: OffsetDateTime::now_utc(),
    }
}
fn parts(q: &MemoryRecallQuery) -> Result<Vec<SemanticPartition>> {
    let mut parts = vec![];
    for scope in [MemoryScope::User, MemoryScope::Workspace] {
        if q.scopes.contains(&scope) {
            parts.push(SemanticPartition::for_owner(
                &q.owner_id,
                if scope == MemoryScope::User {
                    SemanticPartition::parse("USER")?
                } else {
                    SemanticPartition::workspace(&q.workspace_id)?
                },
            )?);
        }
    }
    Ok(parts)
}
async fn inspect(
    index: &SemanticMemoryIndex,
    q: &MemoryRecallQuery,
) -> Result<MemoryVectorIndexState> {
    index
        .inspect_memory_vector_index(&MemoryVectorIndexScope::from_query(q)?)
        .await
}
async fn rebuild(index: &SemanticMemoryIndex, q: &MemoryRecallQuery) -> Result<u32> {
    index
        .rebuild_committed_memory_vectors(&MemoryVectorIndexScope::from_query(q)?)
        .await
}
async fn delete(index: &SemanticMemoryIndex, q: &MemoryRecallQuery) -> Result<u32> {
    index
        .delete_memory_vector_index(&MemoryVectorIndexScope::from_query(q)?)
        .await
}

#[tokio::test]
async fn v024_t31_owner_scope_lifecycle_matches_query() -> Result<()> {
    for owner_index in [1, 2] {
        for scopes in [
            vec![MemoryScope::User],
            vec![MemoryScope::Workspace],
            vec![MemoryScope::User, MemoryScope::Workspace],
            vec![MemoryScope::Session],
        ] {
            let f = setup().await?;
            let q = query(f.owners[owner_index], scopes);
            if q.scopes == [MemoryScope::Session] {
                assert_eq!(
                    inspect(&f.index, &q).await?,
                    MemoryVectorIndexState::Unavailable
                );
                assert!(rebuild(&f.index, &q).await.is_err());
                assert!(delete(&f.index, &q).await.is_err());
                let batch = f
                    .index
                    .load_vector_recall_channel(
                        RecallChannelRequest::for_query(q),
                        &local_vector_query_context(),
                    )
                    .await?;
                assert!(batch.hits.is_empty());
                assert!(batch.degraded_reason.is_some());
                continue;
            }
            let expected = f
                .records
                .iter()
                .filter(|(owner, r)| *owner == q.owner_id && q.scopes.contains(&r.scope))
                .map(|(_, r)| r.memory_id.0)
                .collect::<BTreeSet<_>>();
            assert_eq!(rebuild(&f.index, &q).await? as usize, expected.len());
            for part in parts(&q)? {
                assert!(
                    f.store.active(&part).await?.is_some(),
                    "requested owner partition not built: {}",
                    part.key
                );
            }
            assert_eq!(inspect(&f.index, &q).await?, MemoryVectorIndexState::Ready);
            let hits = f
                .index
                .query_memory_vector_candidates(q.clone(), &local_vector_query_context())
                .await?;
            assert_eq!(
                hits.into_iter()
                    .map(|h| h.memory_id.0)
                    .collect::<BTreeSet<_>>(),
                expected
            );
            assert_eq!(delete(&f.index, &q).await? as usize, expected.len());
            for part in parts(&q)? {
                assert!(f.store.active(&part).await?.is_none());
            }
            assert_eq!(inspect(&f.index, &q).await?, MemoryVectorIndexState::Empty);
            assert!(f
                .store
                .active(&SemanticPartition::parse("USER")?)
                .await?
                .is_none());
        }
    }
    Ok(())
}

#[tokio::test]
async fn v024_t31_workspace_only_is_not_empty() -> Result<()> {
    let f = setup().await?;
    let q = query(f.owners[0], vec![MemoryScope::Workspace]);
    f.index
        .builder()
        .rebuild(&parts(&q)?[0], 0, CancellationToken::new())
        .await?;
    assert!(f
        .store
        .active(&SemanticPartition::parse("USER")?)
        .await?
        .is_none());
    assert_eq!(
        inspect(&f.index, &q).await?,
        MemoryVectorIndexState::Ready,
        "an absent unrequested USER partition must not make WORKSPACE Empty"
    );
    assert_eq!(
        f.index
            .query_memory_vector_candidates(q, &local_vector_query_context())
            .await?
            .len(),
        2
    );
    Ok(())
}

#[tokio::test]
async fn v024_t31_delete_or_rebuild_cannot_cross_owner() -> Result<()> {
    let f = setup().await?;
    for owner in f.owners {
        for part in parts(&query(
            owner,
            vec![MemoryScope::User, MemoryScope::Workspace],
        ))? {
            f.index
                .builder()
                .rebuild(&part, 0, CancellationToken::new())
                .await?;
        }
    }
    let a = query(f.owners[1], vec![MemoryScope::Workspace]);
    let b = query(f.owners[2], vec![MemoryScope::Workspace]);
    let b_part = parts(&b)?[0].clone();
    let b_active = f.store.active(&b_part).await?.unwrap();
    let b_lease = f.store.lease_active(&b_active).await?;
    let page = f.store.vector_page(&b_lease, None, 1).await?;
    let cursor = page
        .next_cursor
        .expect("two workspace records need a cursor");
    let local = f
        .store
        .active(&SemanticPartition::parse("USER")?)
        .await?
        .unwrap();
    let a_user_part = SemanticPartition::for_owner(&a.owner_id, SemanticPartition::parse("USER")?)?;
    let a_user_generation = f
        .store
        .active(&a_user_part)
        .await?
        .unwrap()
        .build
        .generation;
    assert_eq!(delete(&f.index, &a).await?, 2);
    assert!(f.store.active(&parts(&a)?[0]).await?.is_none());
    assert_eq!(
        f.store.active(&b_part).await?.unwrap().build.generation,
        b_active.build.generation
    );
    assert_eq!(
        f.store
            .active(&SemanticPartition::parse("USER")?)
            .await?
            .unwrap()
            .build
            .generation,
        local.build.generation
    );
    assert_eq!(
        f.store
            .vector_page(&b_lease, Some(&cursor), 1)
            .await?
            .rows
            .len(),
        1
    );
    assert_eq!(rebuild(&f.index, &a).await?, 2);
    assert_eq!(
        f.store
            .active(&a_user_part)
            .await?
            .unwrap()
            .build
            .generation,
        a_user_generation
    );
    let a_active = f.store.active(&parts(&a)?[0]).await?.unwrap();
    let a_lease = f.store.lease_active(&a_active).await?;
    assert!(
        f.store
            .vector_page(&a_lease, Some(&cursor), 1)
            .await
            .is_err(),
        "a cursor cannot change owner"
    );
    assert_eq!(
        f.store.active(&b_part).await?.unwrap().build.generation,
        b_active.build.generation
    );
    assert_eq!(
        f.index
            .query_memory_vector_candidates(b, &local_vector_query_context())
            .await?
            .len(),
        2
    );
    f.store
        .release_lease(a_lease.lease_id.as_deref().unwrap())
        .await?;
    f.store
        .release_lease(b_lease.lease_id.as_deref().unwrap())
        .await?;
    Ok(())
}

#[tokio::test]
async fn v024_t31_sqlite_term_index_obeys_owner_scope() -> Result<()> {
    let f = setup().await?;
    for owner in f.owners {
        for scopes in [vec![MemoryScope::User], vec![MemoryScope::Workspace]] {
            let q = query(owner, scopes);
            let scope = MemoryVectorIndexScope::from_query(&q)?;
            assert_eq!(
                f.store.inspect_memory_vector_index(&scope).await?,
                MemoryVectorIndexState::Empty
            );
            let expected = if q.scopes == [MemoryScope::User] {
                1
            } else {
                2
            };
            assert_eq!(
                f.store.rebuild_committed_memory_vectors(&scope).await?,
                expected
            );
            assert_eq!(
                f.store.inspect_memory_vector_index(&scope).await?,
                MemoryVectorIndexState::Ready
            );
            let actual = f
                .store
                .query_memory_vector_candidates(q.clone(), &local_vector_query_context())
                .await?
                .into_iter()
                .map(|h| h.memory_id.0)
                .collect::<BTreeSet<_>>();
            let wanted = f
                .records
                .iter()
                .filter(|(o, r)| *o == owner && q.scopes.contains(&r.scope))
                .map(|(_, r)| r.memory_id.0)
                .collect::<BTreeSet<_>>();
            assert_eq!(actual, wanted);
        }
    }
    let a_ws =
        MemoryVectorIndexScope::from_query(&query(f.owners[1], vec![MemoryScope::Workspace]))?;
    assert_eq!(f.store.delete_memory_vector_index(&a_ws).await?, 2);
    assert_eq!(
        f.store.inspect_memory_vector_index(&a_ws).await?,
        MemoryVectorIndexState::Stale
    );
    for owner in f.owners {
        let q = query(owner, vec![MemoryScope::User, MemoryScope::Workspace]);
        assert_eq!(
            f.store
                .query_memory_vector_candidates(q, &local_vector_query_context())
                .await?
                .len(),
            if owner == f.owners[1] { 1 } else { 3 }
        );
    }
    let session =
        MemoryVectorIndexScope::from_query(&query(f.owners[1], vec![MemoryScope::Session]))?;
    assert_eq!(
        f.store.inspect_memory_vector_index(&session).await?,
        MemoryVectorIndexState::Unavailable
    );
    assert!(f
        .store
        .rebuild_committed_memory_vectors(&session)
        .await
        .is_err());
    assert!(f.store.delete_memory_vector_index(&session).await.is_err());
    Ok(())
}

#[test]
fn v024_t31_scope_validation_and_empty_effective_partitions() -> Result<()> {
    let owner = UserId(uuid::Uuid::new_v4());
    assert!(MemoryVectorIndexScope::new(owner, "shared".into(), vec![]).is_err());
    for workspace in ["", " shared", "shared\n"] {
        assert!(
            MemoryVectorIndexScope::new(owner, workspace.into(), vec![MemoryScope::User]).is_err()
        );
    }
    let scope = MemoryVectorIndexScope::new(
        owner,
        "shared".into(),
        vec![
            MemoryScope::Workspace,
            MemoryScope::Workspace,
            MemoryScope::Session,
        ],
    )?;
    assert_eq!(scope.scopes.len(), 2);
    assert_eq!(scope.partitions()?.len(), 1);
    let scope = MemoryVectorIndexScope::new(owner, "shared".into(), vec![MemoryScope::Session])?;
    assert!(scope.partitions()?.is_empty());
    Ok(())
}

#[tokio::test]
async fn v024_t31_team_demand_never_builds_global_partitions() -> Result<()> {
    let f = setup().await?;
    let scope = MemoryVectorIndexScope::from_query(&query(
        f.owners[1],
        vec![MemoryScope::User, MemoryScope::Workspace],
    ))?;
    let index = f.index;
    let deps = zen_agent_app::RuntimeSemanticMemoryDeps::new(index, f.store.clone(), 7)
        .with_query_boundary(false, Some("local-fixture".into()));
    assert!(deps.request_scope(&scope)?);
    let cancel = CancellationToken::new();
    let worker = {
        let deps = deps.clone();
        let cancel = cancel.clone();
        tokio::spawn(async move { deps.run(cancel).await })
    };
    let ready = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            if deps.snapshot(&scope).await?["state"] == "ready" {
                break;
            }
            tokio::task::yield_now().await;
        }
        Ok::<_, anyhow::Error>(())
    })
    .await;
    cancel.cancel();
    worker.await??;
    ready??;
    for part in scope.partitions()? {
        assert_eq!(f.store.active(&part).await?.unwrap().build.desired_nonce, 7);
    }
    for owner in [f.owners[0], f.owners[2]] {
        for part in parts(&query(
            owner,
            vec![MemoryScope::User, MemoryScope::Workspace],
        ))? {
            assert!(
                f.store.active(&part).await?.is_none(),
                "unrequested partition activated: {}",
                part.key
            );
        }
    }
    let session =
        MemoryVectorIndexScope::from_query(&query(f.owners[1], vec![MemoryScope::Session]))?;
    assert!(!deps.request_scope(&session)?);
    assert_eq!(deps.snapshot(&session).await?["state"], "unavailable");
    Ok(())
}

#[tokio::test]
async fn v024_t31_actorless_team_readiness_requires_trusted_context() -> Result<()> {
    let f = setup().await?;
    let actor = ActorContext::from_verified(
        &TeamUser {
            user_id: f.owners[1],
            display_name: "scope fixture".into(),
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
    let deps = zen_agent_app::RuntimeSemanticMemoryDeps::new(f.index, f.store.clone(), 0)
        .with_query_boundary(false, Some("local-fixture".into()));
    let app = zen_agent_app::RuntimeBuilder::sqlite_defaults()
        .with_database_url(
            format!("sqlite://{}", f._dir.path().join("state.db").display()).replace('\\', "/"),
        )
        .with_sqlite_runtime_state_store((*f.store).clone())
        .with_workspace_root(f._dir.path().join("workspace"))
        .with_semantic_memory_deps(deps)
        .build()
        .await?;
    let snapshot = app
        .get_readiness(zen_agent_app::ReadinessRequest {
            session_id: Some(session.session_id.0.to_string()),
            ..Default::default()
        })
        .await?;
    let semantic = snapshot
        .checks
        .iter()
        .find(|c| c.check_id == "memory.semantic")
        .unwrap();
    let evidence: serde_json::Value = serde_json::from_str(&semantic.evidence_json)?;
    assert_eq!(evidence["reason_code"], "team.retrieval.denied");
    assert!(!semantic.evidence_json.contains("OWNER:"));
    assert!(
        snapshot.workspace_id != session.workspace_id,
        "private workspace disclosed"
    );
    assert!(snapshot
        .checks
        .iter()
        .any(|check| check.reason_code == "readiness.foundation.session_not_found"));

    // Even a malformed private row must not reach the public session decoder.
    let pool = sqlx::SqlitePool::connect_with(
        sqlx::sqlite::SqliteConnectOptions::new()
            .filename(f._dir.path().join("state.db/runtime-v0200.sqlite3")),
    )
    .await?;
    let updated = sqlx::query("UPDATE sessions SET lifecycle_state=? WHERE session_id=?")
        .bind("PRIVATE_LIFECYCLE")
        .bind(session.session_id.0.to_string())
        .execute(&pool)
        .await?;
    assert_eq!(updated.rows_affected(), 1);
    pool.close().await;
    for id in [uuid::Uuid::new_v4(), session.session_id.0] {
        let observed = app
            .get_readiness(zen_agent_app::ReadinessRequest {
                session_id: Some(id.to_string()),
                ..Default::default()
            })
            .await
            .map_err(|_| anyhow::anyhow!("private session decode reached operator readiness"))?;
        assert!(
            observed.workspace_id == snapshot.workspace_id,
            "workspace mismatch"
        );
        assert!(observed
            .checks
            .iter()
            .any(|c| c.reason_code == "readiness.foundation.session_not_found"));
        assert!(observed.checks.iter().all(|c| {
            !c.evidence_json.contains("PRIVATE_LIFECYCLE")
                && !c.evidence_json.contains(&session.workspace_id)
        }));
    }
    // The same Personal runtime can still estimate its own session. The
    // fixture seeds one user memory for each of the three owners.
    let local = app.session().start_session().await?;
    let snapshot = app
        .get_readiness(zen_agent_app::ReadinessRequest {
            session_id: Some(local.session_id),
            prompt_text: Some("target".into()),
            ..Default::default()
        })
        .await?;
    assert!(snapshot
        .checks
        .iter()
        .any(|check| check.reason_code == "readiness.foundation.session_loaded"));
    let prompt = snapshot
        .checks
        .iter()
        .find(|check| check.check_id == "prompt.context")
        .expect("prompt context");
    let evidence: serde_json::Value = serde_json::from_str(&prompt.evidence_json)?;
    assert_eq!(evidence["memory_count"], 1);
    assert!(!prompt.evidence_json.contains("target user fact"));
    Ok(())
}

#[tokio::test]
async fn v024_t31_session_only_has_explicit_lexical_fallback() -> Result<()> {
    let f = setup().await?;
    let session_id = SessionId(uuid::Uuid::new_v4());
    f.store
        .create_session(SessionRecord {
            owner_id: f.owners[0],
            project_id: None,
            repository_binding_id: None,
            repository_binding_version: None,
            base_sha: None,
            head_branch: None,
            session_id: session_id.clone(),
            workspace_id: "shared".into(),
            authorization_root: f._dir.path().to_owned(),
            working_directory: f._dir.path().to_owned(),
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: OffsetDateTime::UNIX_EPOCH,
            updated_at: OffsetDateTime::UNIX_EPOCH,
        })
        .await?;
    let record = f
        .store
        .create_memory(MemoryRecord::new_session(
            "shared".into(),
            session_id.clone(),
            None,
            "target session".into(),
            "target session fact".into(),
            OffsetDateTime::UNIX_EPOCH,
        ))
        .await?;
    let mut q = query(f.owners[0], vec![MemoryScope::Session]);
    q.session_id = Some(session_id);
    assert_eq!(
        inspect(&f.index, &q).await?,
        MemoryVectorIndexState::Unavailable
    );
    let fusion = zen_agent_app::execute_recall_fusion(
        f.store.as_ref(),
        Some(f.index.as_ref()),
        q,
        true,
        &local_vector_query_context(),
    )
    .await;
    assert!(!fusion.authorization_denied);
    assert!(fusion
        .candidates
        .iter()
        .any(|c| c.record.memory_id == record.memory_id));
    let vector = fusion
        .channel_batches
        .iter()
        .find(|b| b.channel == RecallChannel::Vector)
        .unwrap();
    assert_eq!(
        vector.degraded_reason,
        Some(RecallChannelDegradedReason::Unsupported)
    );
    Ok(())
}

#[path = "support/v024_semantic_query.rs"]
mod query_context;

#[path = "support/v024_semantic_lifecycle.rs"]
mod lifecycle;

// This fixture uses the explicit local transport and its original policy.
fn local_vector_query_context() -> zen_agent_domain::MemoryVectorQueryContext {
    zen_agent_domain::MemoryVectorQueryContext {
        policy: Default::default(),
        remote: false,
        provider_boundary_ref: None,
    }
}
