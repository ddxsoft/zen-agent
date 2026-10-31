use super::*;
use history_service::HistoryEvidenceService;
use zen_agent_ports::{HistoryStorePort, RuntimeEventStorePort};

#[tokio::test]
async fn history_service_rechecks_restrictions_and_keeps_cursors_opaque() -> Result<()> {
    let root = tempfile::tempdir()?;
    let store = Arc::new(SqliteRuntimeStateStore::connect("sqlite::memory:").await?);
    let caller = session(&store, root.path(), "one").await?;
    let target = session(&store, root.path(), "one").await?;
    for _ in 0..5 {
        store
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(Uuid::new_v4()),
                session_id: target.session_id.clone(),
                sequence_no: 0,
                event_kind: RuntimeEventKind::UserPromptSubmitted,
                payload_json: serde_json::json!({"prompt_text":"决定采用离线方案"}).to_string(),
                recorded_at: OffsetDateTime::now_utc(),
            })
            .await?;
    }
    while store.project_page(100).await?.has_more {}
    let registry = TurnCancellationRegistry::new(16);
    let context = turn(&registry, &caller);
    context.bind_history_ingress(&caller, &local()).await;
    let grant = context.history_grant().unwrap();
    let service = HistoryEvidenceService::new(
        store.clone(),
        store.clone(),
        Arc::new(zen_agent_adapters::BuiltinPromptInjectionGuard),
    );
    let mut query: HistorySearch =
        serde_json::from_value(serde_json::json!({"query":"离线方案","limit":2}))?;
    let page = service.search(grant, &query).await?;
    assert_eq!(page.hits.len(), 2);
    let cursor = page.next_cursor.unwrap();
    assert!(Uuid::parse_str(&cursor).is_ok());
    query.cursor = Some(cursor);
    assert_eq!(service.search(grant, &query).await?.hits.len(), 2);
    let mut changed = query.clone();
    changed.limit = 3;
    assert!(service.search(grant, &changed).await.is_err());
    let other_registry = TurnCancellationRegistry::new(16);
    let other = turn(&other_registry, &target);
    other.bind_history_ingress(&target, &local()).await;
    assert!(service
        .search(other.history_grant().unwrap(), &query)
        .await
        .is_err());
    store
        .restrict_session_ingress(&target.session_id, Some(ExecutionOrigin::Channel))
        .await?;
    assert!(service.search(grant, &query).await.is_err());
    query.cursor = None;
    assert!(service.search(grant, &query).await?.hits.is_empty());
    Ok(())
}

#[derive(Clone, Copy)]
enum BoundaryFault {
    ModifySource,
    RestrictAfterVerification,
}
struct BoundaryStore {
    inner: Arc<SqliteRuntimeStateStore>,
    raw: sqlx::SqlitePool,
    target: SessionId,
    fault: BoundaryFault,
}
#[async_trait::async_trait]
impl HistoryStorePort for BoundaryStore {
    async fn request_reindex(&self, nonce: u64) -> Result<()> {
        self.inner.request_reindex(nonce).await
    }
    async fn project_page(&self, limit: u16) -> Result<HistoryProjectionProgress> {
        self.inner.project_page(limit).await
    }
    async fn search(
        &self,
        scope: &HistoryAccessScope,
        query: &HistorySearch,
    ) -> Result<HistorySearchPage> {
        let page = self.inner.search(scope, query).await?;
        assert_eq!(page.hits.len(), 1);
        if matches!(self.fault, BoundaryFault::ModifySource) {
            sqlx::query("UPDATE runtime_events SET payload_json=? WHERE event_id=?")
                .bind(serde_json::json!({"prompt_text":"changed-after-search"}).to_string())
                .bind(page.hits[0].anchor.event_id.0.to_string())
                .execute(&self.raw)
                .await?;
        }
        Ok(page)
    }
    async fn verify_anchors(
        &self,
        scope: &HistoryAccessScope,
        anchors: &[HistoryAnchor],
    ) -> Result<()> {
        self.inner.verify_anchors(scope, anchors).await?;
        if matches!(self.fault, BoundaryFault::RestrictAfterVerification) {
            self.inner
                .restrict_session_ingress(&self.target, Some(ExecutionOrigin::Channel))
                .await?;
        }
        Ok(())
    }
    async fn read_anchor(
        &self,
        scope: &HistoryAccessScope,
        anchor: &HistoryAnchor,
        before: u8,
        after: u8,
        cursor: Option<&str>,
    ) -> Result<HistoryReadPage> {
        self.inner
            .read_anchor(scope, anchor, before, after, cursor)
            .await
    }
}

async fn boundary_fault(fault: BoundaryFault, expected: &str) -> Result<()> {
    let root = tempfile::tempdir()?;
    let url = format!("sqlite://{}", root.path().join("history.sqlite").display());
    let store = Arc::new(SqliteRuntimeStateStore::connect(&url).await?);
    let caller = session(&store, root.path(), "one").await?;
    let target = session(&store, root.path(), "one").await?;
    store
        .append_event(RuntimeEventRecord {
            event_id: RuntimeEventId(Uuid::new_v4()),
            session_id: target.session_id.clone(),
            sequence_no: 0,
            event_kind: RuntimeEventKind::UserPromptSubmitted,
            payload_json: serde_json::json!({"prompt_text":"原始讨论证据"}).to_string(),
            recorded_at: OffsetDateTime::now_utc(),
        })
        .await?;
    while store.project_page(100).await?.has_more {}
    let backend = Arc::new(BoundaryStore {
        inner: store.clone(),
        raw: sqlx::SqlitePool::connect(&url).await?,
        target: target.session_id,
        fault,
    });
    let service = HistoryEvidenceService::new(
        store,
        backend,
        Arc::new(zen_agent_adapters::BuiltinPromptInjectionGuard),
    );
    let registry = TurnCancellationRegistry::new(16);
    let context = turn(&registry, &caller);
    context.bind_history_ingress(&caller, &local()).await;
    let query: HistorySearch = serde_json::from_value(serde_json::json!({"query":"讨论证据"}))?;
    let error = service
        .search(context.history_grant().unwrap(), &query)
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), expected);
    Ok(())
}

#[tokio::test]
async fn history_service_refuses_source_changed_after_search() -> Result<()> {
    boundary_fault(BoundaryFault::ModifySource, "history.source_changed").await
}

#[tokio::test]
async fn history_service_refuses_scope_changed_after_source_verification() -> Result<()> {
    boundary_fault(
        BoundaryFault::RestrictAfterVerification,
        "history.authorization_changed",
    )
    .await
}
