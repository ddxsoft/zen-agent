use anyhow::Result;
use std::sync::Arc;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_adapters::TeamKnowledgeRegistry;
use zen_agent_adapters::{KnowledgeBackendRegistration, StaticKnowledgeBackendRegistry};
use zen_agent_app::{team_retrieval::TeamRetrievalService, workspace::WorkspaceService};
use zen_agent_domain::*;
use zen_agent_ports::*;

#[tokio::test]
async fn retrieval_never_crosses_owner_or_target_project() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let url = format!("sqlite://{}", temp.path().join("retrieval.db").display()).replace('\\', "/");
    let store = Arc::new(SqliteRuntimeStateStore::connect(&url).await?);
    let mut actors = Vec::new();
    for name in ["A", "B"] {
        let user = TeamUser {
            user_id: UserId(uuid::Uuid::new_v4()),
            display_name: name.into(),
            org_role: OrgRole::Member,
            enabled: true,
        };
        store.create_user(&user).await?;
        actors.push(ActorContext::from_verified(
            &user,
            ExecutionOrigin::RemoteHttp,
        ));
    }
    let (a, b) = (&actors[0], &actors[1]);
    let ws = WorkspaceService::new(store.clone(), temp.path().join("users"))?;
    let mut sessions = Vec::new();
    let mut projects = Vec::new();
    for actor in [a, b] {
        let project = TeamProject {
            project_id: ProjectId(uuid::Uuid::new_v4()),
            name: "project".into(),
            enabled: true,
        };
        store.create_project(&project).await?;
        store
            .set_project_member(
                &project.project_id,
                &actor.user_id(),
                ProjectRole::Maintainer,
            )
            .await?;
        let workspace = Workspace {
            workspace_id: WorkspaceId(uuid::Uuid::new_v4().to_string()),
            owner_id: actor.user_id(),
            project_id: Some(project.project_id),
            name: "workspace".into(),
            container_image: "default".into(),
            is_default: false,
            archived: false,
        };
        store.create_workspace(&workspace).await?;
        sessions.push(
            ws.create_session(actor, Some(&workspace.workspace_id), None)
                .await?,
        );
        projects.push(project);
    }
    let (sa, sb) = (&sessions[0], &sessions[1]);
    let service = TeamRetrievalService::new(store.clone());
    let ma = service
        .create_memory(
            a,
            &sa.session_id,
            MemoryRecord::new_user(
                "shared term".into(),
                "private A shared term".into(),
                time::OffsetDateTime::now_utc(),
            ),
        )
        .await?;
    let mb = service
        .create_memory(
            b,
            &sb.session_id,
            MemoryRecord::new_user(
                "shared term".into(),
                "private B shared term".into(),
                time::OffsetDateTime::now_utc(),
            ),
        )
        .await?;
    assert!(service
        .get_memory(a, &sa.session_id, &mb.memory_id)
        .await?
        .is_none());
    assert!(service
        .get_memory(b, &sb.session_id, &ma.memory_id)
        .await?
        .is_none());
    assert!(service
        .owner(a, &sb.session_id, "task", "turn")
        .await
        .is_err());
    for _ in 0..2 {
        let hits = service.recall(a, &sa.session_id, "shared term", 1).await?;
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].record.memory_id, ma.memory_id);
    }
    let personal = ws.create_session(a, None, None).await?;
    let workspace_memory = service
        .create_memory(
            a,
            &sa.session_id,
            MemoryRecord::new_workspace(
                sa.workspace_id.clone(),
                "context".into(),
                "workspace private".into(),
                time::OffsetDateTime::now_utc(),
            ),
        )
        .await?;
    let session_memory = service
        .create_memory(
            a,
            &sa.session_id,
            MemoryRecord::new_session(
                sa.workspace_id.clone(),
                sa.session_id.clone(),
                None,
                "context".into(),
                "session private".into(),
                time::OffsetDateTime::now_utc(),
            ),
        )
        .await?;
    for memory in [&workspace_memory, &session_memory] {
        assert!(service
            .get_memory(a, &sa.session_id, &memory.memory_id)
            .await?
            .is_some());
        assert!(service
            .get_memory(a, &personal.session_id, &memory.memory_id)
            .await?
            .is_none());
    }
    // The original single-user entry cannot resolve a team-owned record.
    assert!(store.get_memory(&mb.memory_id).await?.is_none());
    assert!(store.update_memory(mb.clone()).await.is_err());
    let query = MemoryRecallQuery {
        owner_id: a.user_id(),
        workspace_id: sa.workspace_id.clone(),
        session_id: Some(sa.session_id.clone()),
        scopes: vec![
            MemoryScope::User,
            MemoryScope::Workspace,
            MemoryScope::Session,
        ],
        external_scope: None,
        prompt: "shared term".into(),
        limit: 1,
        char_budget: 8192,
        min_score: None,
        now: time::OffsetDateTime::now_utc(),
    };
    for batch in [
        store
            .load_fts_recall_channel(RecallChannelRequest::for_query(query.clone()))
            .await?,
        store
            .load_keyword_recall_channel(RecallChannelRequest::for_query(query.clone()))
            .await?,
    ] {
        assert_eq!(batch.hits.len(), 1);
        assert_eq!(batch.hits[0].identity.0, ma.memory_id);
    }
    assert!(store
        .resolve_recall_records(&query, &[MemoryIdentity(mb.memory_id.clone())])
        .await?
        .is_empty());
    let identity = EmbeddingIdentity {
        model_id: "fixture".into(),
        model_revision: "a".repeat(40),
        weights_sha256: "a".repeat(64),
        tokenizer_sha256: "b".repeat(64),
        dimensions: 384,
        preprocessing_revision: 1,
        chunk_revision: 1,
        pooling_revision: 1,
        runtime_revision: "fixture".into(),
    };
    let mut builds = Vec::new();
    for (actor, memory) in [(a, &ma), (b, &mb)] {
        let partition =
            SemanticPartition::for_owner(&actor.user_id(), SemanticPartition::parse("USER")?)?;
        let build = store.begin_build(&partition, &identity, 1).await?;
        let page = store.source_page(&build, None, 1).await?;
        assert_eq!(page.rows.len(), 1);
        let source = &page.rows[0];
        assert_eq!(source.memory.memory_id, memory.memory_id);
        let mut vector = vec![0.; 384];
        vector[0] = 1.;
        store
            .stage_vectors(
                &build,
                &[SemanticVectorRow {
                    memory_id: memory.memory_id.clone(),
                    chunk_no: 0,
                    source_revision: source.source_revision,
                    source_digest: source.source_digest.clone(),
                    start_byte: 0,
                    end_byte: memory.content.len() as u32,
                    vector,
                }],
            )
            .await?;
        store.publish(&build).await?;
        let active = store.active(&partition).await?.unwrap();
        let vectors = store.vector_page(&active, None, 1).await?;
        assert_eq!(vectors.rows.len(), 1);
        assert_eq!(vectors.rows[0].memory_id, memory.memory_id);
        builds.push(build);
    }
    let foreign_cursor = format!("{}/{}", builds[1].generation, mb.memory_id.0);
    assert!(store
        .source_page(&builds[0], Some(&foreign_cursor), 1)
        .await
        .is_err());
    let active = store.active(&builds[0].partition).await?.unwrap();
    assert!(store
        .vector_page(&active, Some(&format!("{foreign_cursor}/0")), 1)
        .await
        .is_err());
    // Project-bound knowledge receives its native source filter before searching.
    let raw = sqlx::SqlitePool::connect(&url).await?;
    let local_changes: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM semantic_memory_changes WHERE partition_key='USER'",
    )
    .fetch_one(&raw)
    .await?;
    assert_eq!(
        local_changes, 0,
        "team writes must not pass through the global USER namespace"
    );
    let backend = KnowledgeBackendId::new("native")?;
    for (project, source) in projects.iter().zip(["source-a", "source-b"]) {
        sqlx::query(
            "INSERT INTO team_knowledge_sources(project_id,backend_id,source_id) VALUES(?,?,?)",
        )
        .bind(project.project_id.0.to_string())
        .bind(backend.as_str())
        .bind(source)
        .execute(&raw)
        .await?;
    }
    let native = Arc::new(ScopedBackend(true));
    let mut unsupported = descriptor()?;
    unsupported.backend_id = KnowledgeBackendId::new("unsupported")?;
    sqlx::query(
        "INSERT INTO team_knowledge_sources(project_id,backend_id,source_id) VALUES(?,?,?)",
    )
    .bind(projects[0].project_id.0.to_string())
    .bind("unsupported")
    .bind("source-a")
    .execute(&raw)
    .await?;
    let mut bound = descriptor()?;
    bound.policy.required = true;
    bound.policy.prompt_retrieval = KnowledgePromptRetrievalPolicy::Automatic;
    let registry = TeamKnowledgeRegistry::new(
        Arc::new(StaticKnowledgeBackendRegistry::new(
            vec![
                KnowledgeBackendRegistration {
                    descriptor: bound,
                    retriever: native,
                },
                KnowledgeBackendRegistration {
                    descriptor: unsupported,
                    retriever: Arc::new(ScopedBackend(false)),
                },
            ],
            Vec::new(),
        )),
        store.clone(),
    );
    let mut scopes = Vec::new();
    let mut retrievers = Vec::new();
    for (actor, session, source) in [(a, sa, "source-a"), (b, sb, "source-b")] {
        let owner = service
            .owner(actor, &session.session_id, "task", "turn")
            .await?;
        let scope = KnowledgeRequestScope::from_team_context(
            owner,
            session.authorization_root.clone(),
            [backend.clone()],
        )?;
        let KnowledgeRetrieverLookup::Found(retriever) =
            registry.resolve_retriever(&scope, &backend).await?
        else {
            panic!("bound backend missing")
        };
        for _ in 0..2 {
            let hits = retriever
                .search(knowledge_query(scope.clone(), Vec::new())?)
                .await?
                .hits;
            assert_eq!(hits.len(), 1);
            assert_eq!(hits[0].citation.reference.source_id.as_str(), source);
        }
        scopes.push(scope);
        retrievers.push(retriever);
    }
    let unsupported_scope = KnowledgeRequestScope::from_team_context(
        service.owner(a, &sa.session_id, "task", "turn").await?,
        sa.authorization_root.clone(),
        [KnowledgeBackendId::new("unsupported")?],
    )?;
    assert!(registry
        .resolve_retriever(&unsupported_scope, &KnowledgeBackendId::new("unsupported")?)
        .await
        .is_err());
    assert_ne!(scopes[0].cache_namespace(), scopes[1].cache_namespace());
    assert!(retrievers[0]
        .search(knowledge_query(
            scopes[0].clone(),
            vec![KnowledgeSourceId::new("source-b")?]
        )?)
        .await
        .is_err());
    let foreign = retrievers[1]
        .search(knowledge_query(scopes[1].clone(), Vec::new())?)
        .await?
        .hits
        .remove(0)
        .citation
        .reference;
    assert!(retrievers[0].fetch(foreign).await.is_err());
    // Trusted local sessions retain project and owner boundaries even with forged candidate IDs.
    let mut history_sessions = Vec::new();
    for session in [sa, sb] {
        let mut local = session.clone();
        local.session_id = SessionId(uuid::Uuid::new_v4());
        // Fixture-only trusted ingress evidence; normal team sessions remain unclassified/restricted.
        let local = store.create_session(local).await?;
        sqlx::query("UPDATE sessions SET ingress_authority_restriction='local_capable' WHERE session_id=? AND owner_id=?").bind(local.session_id.0.to_string()).bind(local.owner_id.0.to_string()).execute(&raw).await?;
        history_sessions.push(local);
    }
    for (i, session) in history_sessions.iter().enumerate() {
        for n in 0..2 {
            store
                .append_event(RuntimeEventRecord {
                    event_id: RuntimeEventId(uuid::Uuid::new_v4()),
                    session_id: session.session_id.clone(),
                    sequence_no: 0,
                    event_kind: RuntimeEventKind::UserPromptSubmitted,
                    payload_json:
                        serde_json::json!({"prompt_text":format!("shared private history {i} {n}")})
                            .to_string(),
                    recorded_at: time::OffsetDateTime::now_utc(),
                })
                .await?;
        }
    }
    while store.project_page(100).await?.has_more {}
    let mut history_scopes = Vec::new();
    let mut pages = Vec::new();
    let search: HistorySearch =
        serde_json::from_value(serde_json::json!({"query":"shared","limit":1}))?;
    for (actor, session) in [(a, &history_sessions[0]), (b, &history_sessions[1])] {
        let scope = HistoryAccessScope {
            owner: service
                .owner(actor, &session.session_id, "task", "turn")
                .await?,
            allowed_session_ids: history_sessions
                .iter()
                .map(|s| s.session_id.clone())
                .collect(),
        };
        let page = store.search(&scope, &search).await?;
        assert_eq!(page.hits.len(), 1);
        assert_eq!(page.hits[0].anchor.session_id, session.session_id);
        assert_eq!(
            store
                .read_anchor(&scope, &page.hits[0].anchor, 0, 0, None)
                .await?
                .messages
                .len(),
            1
        );
        history_scopes.push(scope);
        pages.push(page);
    }
    assert!(store
        .read_anchor(&history_scopes[0], &pages[1].hits[0].anchor, 0, 0, None)
        .await
        .is_err());
    let mut wrong_cursor = search.clone();
    wrong_cursor.cursor = pages[1].next_cursor.clone();
    assert!(wrong_cursor.cursor.is_some());
    assert!(store
        .search(&history_scopes[0], &wrong_cursor)
        .await
        .is_err());
    // Denied, unbound and unreadable bindings are distinct. Only the affected
    // project must fail closed, without exposing an id or a storage error.
    let invalidate =
        "UPDATE team_knowledge_sources SET source_id=? WHERE project_id=? AND backend_id='native'";
    let project = projects[0].project_id.0.to_string();
    let changed = sqlx::query(invalidate)
        .bind("invalid source")
        .bind(&project)
        .execute(&raw)
        .await?;
    assert_eq!(changed.rows_affected(), 1);
    for error in [
        registry.list_descriptors(&scopes[0]).await.unwrap_err(),
        registry
            .resolve_workspace_descriptors(&scopes[0])
            .await
            .unwrap_err(),
    ] {
        let failure = error
            .downcast_ref::<KnowledgeBackendFailure>()
            .expect("sanitized binding failure");
        assert_eq!(
            failure.kind,
            KnowledgeBackendFailureKind::BindingUnavailable
        );
        assert!(!error.to_string().contains("invalid source"));
    }
    assert!(registry
        .inspect_descriptor(&scopes[0], &backend)
        .await
        .is_err());
    assert_eq!(registry.list_descriptors(&scopes[1]).await?.len(), 1);
    assert_eq!(
        registry
            .resolve_workspace_descriptors(&scopes[1])
            .await?
            .len(),
        1
    );
    let restored = sqlx::query(invalidate)
        .bind("source-a")
        .bind(&project)
        .execute(&raw)
        .await?;
    assert_eq!(restored.rows_affected(), 1);
    assert_eq!(registry.list_descriptors(&scopes[0]).await?.len(), 1);

    // An existing scope and resolved retriever must not cache project membership.
    store
        .remove_project_member(&projects[0].project_id, &a.user_id())
        .await?;
    assert!(registry.list_descriptors(&scopes[0]).await?.is_empty());
    assert!(registry
        .resolve_workspace_descriptors(&scopes[0])
        .await?
        .is_empty());
    assert!(matches!(
        registry.inspect_descriptor(&scopes[0], &backend).await?,
        KnowledgeDescriptorLookup::NotFound { .. }
    ));
    assert!(retrievers[0]
        .search(knowledge_query(scopes[0].clone(), Vec::new())?)
        .await
        .is_err());
    assert!(store.search(&history_scopes[0], &search).await.is_err());
    assert!(service
        .recall(a, &sa.session_id, "shared term", 1)
        .await
        .is_err());
    assert!(service
        .get_memory(a, &sa.session_id, &ma.memory_id)
        .await
        .is_err());
    Ok(())
}

fn capabilities() -> KnowledgeBackendCapabilities {
    KnowledgeBackendCapabilities::new(
        true, false, false, true, true, true, true, 4096, 10, 10, 65536,
    )
    .unwrap()
}
fn descriptor() -> Result<KnowledgeBackendDescriptor> {
    KnowledgeBackendDescriptor::new(
        KnowledgeBackendId::new("native")?,
        KnowledgeTitle::new("native")?,
        KnowledgeAdapterKind::new("test")?,
        KnowledgeBackendPolicy {
            enabled: true,
            required: false,
            prompt_retrieval: KnowledgePromptRetrievalPolicy::Disabled,
        },
        KnowledgeBackendLocation::Endpoint(KnowledgeUri::new("https://native.example")?),
        KnowledgeBackendSourceScope::Workspace,
        Vec::new(),
        None,
        KnowledgeBackendAccessPolicy {
            allow_network: false,
            allow_local_process: false,
        },
        capabilities(),
    )
}
fn knowledge_query(
    scope: KnowledgeRequestScope,
    source_ids: Vec<KnowledgeSourceId>,
) -> Result<KnowledgeQuery> {
    KnowledgeQuery::new(
        scope,
        KnowledgeQueryText::new("shared")?,
        vec![KnowledgeBackendId::new("native")?],
        source_ids,
        KnowledgeMetadata::empty(),
        1,
        1024,
        time::OffsetDateTime::now_utc() + time::Duration::seconds(5),
    )
}
struct ScopedBackend(bool);
#[async_trait::async_trait]
impl KnowledgeRetrieverPort for ScopedBackend {
    fn supports_source_scope(&self) -> bool {
        self.0
    }
    async fn capabilities(&self) -> Result<KnowledgeBackendCapabilities> {
        Ok(capabilities())
    }
    async fn search(&self, query: KnowledgeQuery) -> Result<KnowledgeSearchResult> {
        assert_eq!(
            query.source_ids.len(),
            1,
            "native search must be scoped before reading candidates"
        );
        let hit = KnowledgeHit {
            citation: KnowledgeCitation {
                reference: KnowledgeReference {
                    backend_id: KnowledgeBackendId::new("native")?,
                    source_id: query.source_ids[0].clone(),
                    document_id: KnowledgeDocumentId::new("document")?,
                    chunk_id: None,
                    uri: None,
                    content_digest: None,
                },
                title: KnowledgeTitle::new("shared")?,
            },
            excerpt: KnowledgeExcerpt::new("shared")?,
            relevance: KnowledgeRelevance::new(1, Some(900))?,
            freshness: KnowledgeFreshness { updated_at: None },
            metadata: KnowledgeMetadata::empty(),
        };
        KnowledgeSearchResult::new(
            vec![hit],
            KnowledgeSearchDiagnostics {
                backend_request_id: None,
                state: KnowledgeSearchState::Ready,
                reason_code: KnowledgeReasonCode::SearchReady,
                message: None,
                candidate_count: 1,
                returned_count: 1,
                truncated: false,
            },
        )
    }
    async fn fetch(&self, _: KnowledgeReference) -> Result<Option<KnowledgeDocument>> {
        Ok(None)
    }
}
