use super::*;
use std::sync::atomic::AtomicUsize;

use zen_agent_domain::MemoryVectorQueryContext as QueryContext;
fn local_context() -> QueryContext {
    QueryContext {
        policy: ContextBudgetPolicy::default(),
        remote: false,
        provider_boundary_ref: None,
    }
}
async fn recall(
    index: &SemanticMemoryIndex,
    q: MemoryRecallQuery,
    context: &QueryContext,
) -> Result<Vec<MemoryVectorCandidate>> {
    index.query_memory_vector_candidates(q, context).await
}

#[tokio::test]
async fn v024_t32_real_policy_controls_embed_dispatch() -> Result<()> {
    let mut observed = vec![];
    let mut expected = vec![];
    for case in [
        "remote_disabled",
        "remote_no_boundary",
        "remote_allowed",
        "zero_chars",
        "unicode_chars",
        "secret",
        "missing_ledger",
        "quota_exceeded",
        "missing_model",
        "nonce_changed",
    ] {
        let f = setup().await?;
        let mut context = local_context();
        let owner = if matches!(case, "missing_ledger" | "quota_exceeded") {
            f.owners[1]
        } else {
            f.owners[0]
        };
        let mut q = query(owner, vec![MemoryScope::Workspace]);
        q.prompt = "天地🧭 query".into();
        f.index
            .rebuild_committed_memory_vectors(&MemoryVectorIndexScope::from_query(&q)?)
            .await?;
        f.embedding.requests.lock().unwrap().clear();
        if case == "quota_exceeded" {
            let pool = sqlx::SqlitePool::connect(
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
            let changed = sqlx::query("UPDATE team_users SET daily_token_quota=0 WHERE user_id=?")
                .bind(owner.0.to_string())
                .execute(&pool)
                .await?;
            assert_eq!(changed.rows_affected(), 1);
            pool.close().await;
        }
        match case {
            "remote_disabled" => {
                context.remote = true;
                context.provider_boundary_ref = Some("fixture-provider".into());
            }
            "remote_no_boundary" => {
                context.remote = true;
                context.policy.remote_embedding_enabled = true;
            }
            "remote_allowed" => {
                context.remote = true;
                context.policy.remote_embedding_enabled = true;
                context.provider_boundary_ref = Some("fixture-provider".into());
            }
            "zero_chars" => context.policy.embedding_query_max_chars = 0,
            "unicode_chars" => context.policy.embedding_query_max_chars = 3,
            "secret" => q.prompt = "token=DO_NOT_SEND".into(),
            "missing_model" => f.embedding.healthy.store(false, Ordering::SeqCst),
            _ => {}
        }
        let index = if case == "missing_ledger" {
            Arc::new(SemanticMemoryIndex::new(
                f.store.clone(),
                f.store.clone(),
                f.embedding.clone(),
                SemanticRecallPolicy {
                    enabled: true,
                    calibration: f.index.calibration().clone(),
                },
            )?)
        } else {
            f.index
        };
        if case == "nonce_changed" {
            let _deps =
                zen_agent_app::RuntimeSemanticMemoryDeps::new(index.clone(), f.store.clone(), 17)
                    .with_query_boundary(false, Some("local-fixture".into()));
        }
        let result = recall(index.as_ref(), q, &context).await;
        let requests = f.embedding.requests.lock().unwrap();
        let sent = requests
            .iter()
            .flat_map(|r| r.texts.clone())
            .collect::<Vec<_>>();
        observed.push((case, result.is_ok(), sent));
        expected.push(match case {
            "remote_allowed" => (case, true, vec!["天地🧭 query".into()]),
            "unicode_chars" => (case, true, vec!["天地🧭".into()]),
            _ => (case, false, vec![]),
        });
    }
    assert_eq!(
        observed, expected,
        "actual provider dispatch must honor every trusted input"
    );
    Ok(())
}

struct ObservedStore {
    inner: Arc<SqliteRuntimeStateStore>,
    active_calls: AtomicUsize,
    lease_calls: AtomicUsize,
    page_calls: AtomicUsize,
}
#[async_trait]
impl SemanticMemoryStorePort for ObservedStore {
    async fn begin_build(
        &self,
        p: &SemanticPartition,
        i: &EmbeddingIdentity,
        n: u64,
    ) -> Result<SemanticBuild> {
        self.inner.begin_build(p, i, n).await
    }
    async fn source_page(
        &self,
        b: &SemanticBuild,
        c: Option<&str>,
        l: u16,
    ) -> Result<SemanticSourcePage> {
        self.inner.source_page(b, c, l).await
    }
    async fn stage_vectors(&self, b: &SemanticBuild, r: &[SemanticVectorRow]) -> Result<()> {
        self.inner.stage_vectors(b, r).await
    }
    async fn stage_privacy_exclusions(
        &self,
        b: &SemanticBuild,
        r: &[SemanticPrivacyExclusion],
    ) -> Result<()> {
        self.inner.stage_privacy_exclusions(b, r).await
    }
    async fn publish(&self, b: &SemanticBuild) -> Result<SemanticPublish> {
        self.inner.publish(b).await
    }
    async fn active(&self, p: &SemanticPartition) -> Result<Option<SemanticActive>> {
        self.active_calls.fetch_add(1, Ordering::SeqCst);
        self.inner.active(p).await
    }
    async fn lease_active(&self, a: &SemanticActive) -> Result<SemanticActive> {
        self.lease_calls.fetch_add(1, Ordering::SeqCst);
        self.inner.lease_active(a).await
    }
    async fn release_lease(&self, l: &str) -> Result<()> {
        self.inner.release_lease(l).await
    }
    async fn vector_page(
        &self,
        a: &SemanticActive,
        c: Option<&str>,
        l: u16,
    ) -> Result<SemanticVectorPage> {
        self.page_calls.fetch_add(1, Ordering::SeqCst);
        self.inner.vector_page(a, c, l).await
    }
    async fn invalidate(&self, p: &SemanticPartition) -> Result<()> {
        self.inner.invalidate(p).await
    }
    async fn discard_build(&self, b: &SemanticBuild) -> Result<()> {
        self.inner.discard_build(b).await
    }
    async fn retire_partition(&self, p: &SemanticPartition) -> Result<u32> {
        self.inner.retire_partition(p).await
    }
    async fn recover_staging(&self) -> Result<u32> {
        self.inner.recover_staging().await
    }
    async fn cleanup_inactive(&self) -> Result<u32> {
        self.inner.cleanup_inactive().await
    }
}

#[tokio::test]
async fn v024_t32_worker_builds_requested_owner_partition() -> Result<()> {
    let f = setup().await?;
    let observed = Arc::new(ObservedStore {
        inner: f.store.clone(),
        active_calls: AtomicUsize::new(0),
        lease_calls: AtomicUsize::new(0),
        page_calls: AtomicUsize::new(0),
    });
    let calibration = f.index.calibration().clone();
    let index = Arc::new(SemanticMemoryIndex::new(
        f.store.clone(),
        observed.clone(),
        f.embedding.clone(),
        SemanticRecallPolicy {
            enabled: true,
            calibration,
        },
    )?);
    let deps = zen_agent_app::RuntimeSemanticMemoryDeps::new(index.clone(), observed.clone(), 0)
        .with_query_boundary(false, Some("local-fixture".into()));
    let q = query(f.owners[1], vec![MemoryScope::Workspace]);
    let scope = MemoryVectorIndexScope::from_query(&q)?;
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
    let _app = zen_agent_app::RuntimeBuilder::sqlite_defaults()
        .with_database_url(
            format!("sqlite://{}", f._dir.path().join("state.db").display()).replace('\\', "/"),
        )
        .with_sqlite_runtime_state_store((*f.store).clone())
        .with_workspace_root(f._dir.path().join("workspace"))
        .with_session_workspace(Arc::new(zen_agent_app::workspace::WorkspaceService::new(
            f.store.clone(),
            f._dir.path().join("workspace"),
        )?))
        .with_team_enforced(true)
        .with_team_risk_policy_path(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../packaging/policies/team-risk-policy.toml"),
        )
        .with_semantic_memory_deps(deps)
        .build()
        .await?;
    observed.active_calls.store(0, Ordering::SeqCst);
    observed.lease_calls.store(0, Ordering::SeqCst);
    observed.page_calls.store(0, Ordering::SeqCst);
    let hits = recall(index.as_ref(), q, &local_context()).await?;
    assert_eq!(hits.len(), 2);
    assert_eq!(observed.lease_calls.load(Ordering::SeqCst), 1);
    assert_eq!(observed.page_calls.load(Ordering::SeqCst), 1);
    eprintln!(
        "semantic_request active_prechecks={} read_leases={} vector_pages={}",
        observed.active_calls.load(Ordering::SeqCst),
        observed.lease_calls.load(Ordering::SeqCst),
        observed.page_calls.load(Ordering::SeqCst)
    );
    assert_eq!(
        observed.active_calls.load(Ordering::SeqCst),
        1,
        "one observed active precheck per requested partition, with lease/page fences retained"
    );
    assert!(f
        .store
        .active(&SemanticPartition::parse("USER")?)
        .await?
        .is_none());
    Ok(())
}

#[tokio::test]
async fn v024_t32_remote_permission_does_not_relabel_local_backend() -> Result<()> {
    let f = setup().await?;
    let deps = zen_agent_app::RuntimeSemanticMemoryDeps::new(f.index, f.store.clone(), 0)
        .with_query_boundary(false, Some("local-fixture".into()));
    let mut policy = ContextBudgetPolicy::default();
    policy.remote_embedding_enabled = true;
    let app = zen_agent_app::RuntimeBuilder::sqlite_defaults()
        .with_database_url(
            format!("sqlite://{}", f._dir.path().join("state.db").display()).replace('\\', "/"),
        )
        .with_sqlite_runtime_state_store((*f.store).clone())
        .with_workspace_root(f._dir.path().join("workspace"))
        .with_context_budget_policy(policy)
        .with_semantic_memory_deps(deps)
        .build()
        .await?;
    let projection = app
        .memory()
        .recall_memory_on_demand(zen_agent_app::MemoryOnDemandRecallInput {
            workspace_id: "shared".into(),
            session_id: None,
            query_text: "target".into(),
            scopes: vec!["WORKSPACE".into()],
            limit: 1,
            min_score: Some(1),
            external_scope: None,
            char_budget: 4096,
        })
        .await?;
    assert_ne!(
        projection.degraded_reason.as_deref(),
        Some("vector_privacy_denied"),
        "permission to use a remote provider must not label an installed local backend as remote"
    );
    Ok(())
}
