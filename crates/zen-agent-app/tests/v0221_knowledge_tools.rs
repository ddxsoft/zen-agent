#[path = "support/v0221_knowledge.rs"]
mod support;
use anyhow::Result;
use serde_json::json;
use zen_agent_app::retrieval_test_support::*;

#[tokio::test]
async fn current_reference_trust_policy_is_checked_before_backend_fetch() -> Result<()> {
    let f = Fixture::filesystem().await?;
    let r = search(&f).await?;
    let now = time::OffsetDateTime::now_utc();
    let id = f
        .harness
        .references()
        .issue(&scope(&f.a), &r.hits[0].citation.reference, now)?;
    f.trust_allowed
        .store(false, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(
        reason(
            f.harness
                .fetch(
                    &f.a,
                    &json!({"reference_id":id}).to_string(),
                    Fixture::deadline(),
                    now
                )
                .await
        ),
        "knowledge.scope_denied"
    );
    assert_eq!(f.fetches(), 0);
    Ok(())
}

struct ExplicitChanged;
struct InvalidFetch {
    inner: std::sync::Arc<dyn zen_agent_ports::KnowledgeRetrieverPort>,
    which: usize,
    calls: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}
#[async_trait::async_trait]
impl zen_agent_ports::KnowledgeRetrieverPort for InvalidFetch {
    async fn capabilities(&self) -> Result<KnowledgeBackendCapabilities> {
        self.inner.capabilities().await
    }
    async fn search(&self, q: KnowledgeQuery) -> Result<KnowledgeSearchResult> {
        self.inner.search(q).await
    }
    async fn fetch(&self, r: KnowledgeReference) -> Result<Option<KnowledgeDocument>> {
        self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if self.which == 7 {
            anyhow::bail!("resource_changed raw-secret diagnostic");
        }
        let mut d = self.inner.fetch(r).await?.unwrap();
        match self.which {
            0 => d.citation.reference.backend_id = KnowledgeBackendId::new("remote")?,
            1 => d.citation.reference.source_id = KnowledgeSourceId::new("other")?,
            2 => d.citation.reference.document_id = KnowledgeDocumentId::new("other")?,
            3 => d.citation.reference.chunk_id = Some(KnowledgeChunkId::new("other")?),
            4 => d.citation.reference.uri = Some(KnowledgeUri::new("knowledge://docs/other.md")?),
            5 => d.citation.reference.content_digest = Some(KnowledgeContentDigest::new("other")?),
            _ => d.content = serde_json::from_value(json!("x".repeat(65537)))?,
        }
        Ok(Some(d))
    }
}
#[tokio::test]
async fn backend_cannot_substitute_any_reference_identity_or_return_oversized_document(
) -> Result<()> {
    let f = Fixture::filesystem().await?;
    let r = search(&f).await?;
    let now = time::OffsetDateTime::now_utc();
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let id = f
        .harness
        .references()
        .issue(&scope(&f.a), &r.hits[0].citation.reference, now)?;
    for which in 0..8 {
        *f.registry.0.lock().unwrap() =
            std::sync::Arc::new(zen_agent_adapters::StaticKnowledgeBackendRegistry::new(
                vec![zen_agent_adapters::KnowledgeBackendRegistration {
                    descriptor: f.descriptor.clone(),
                    retriever: std::sync::Arc::new(InvalidFetch {
                        inner: f.retriever.inner.clone(),
                        which,
                        calls: calls.clone(),
                    }),
                }],
                vec![],
            ));
        let e = f
            .harness
            .fetch(
                &f.a,
                &json!({"reference_id":id}).to_string(),
                Fixture::deadline(),
                now,
            )
            .await
            .err()
            .expect("must reject");
        assert_eq!(
            e.reason_code(),
            if which < 6 {
                "knowledge.resource_changed"
            } else if which == 6 {
                "knowledge.backend_response_limit"
            } else {
                "knowledge.backend_unavailable"
            }
        );
        assert!(!e.to_string().contains("raw-secret"));
    }
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 8);
    Ok(())
}
#[async_trait::async_trait]
impl zen_agent_ports::KnowledgeRetrieverPort for ExplicitChanged {
    async fn capabilities(&self) -> Result<KnowledgeBackendCapabilities> {
        Ok(zen_agent_adapters::filesystem_knowledge_capabilities())
    }
    async fn search(&self, _: KnowledgeQuery) -> Result<KnowledgeSearchResult> {
        anyhow::bail!("not a search fixture")
    }
    async fn fetch(&self, _: KnowledgeReference) -> Result<Option<KnowledgeDocument>> {
        Err(KnowledgeFetchError::ResourceChanged.into())
    }
}
#[tokio::test]
async fn typed_resource_changed_is_preserved_without_guessing_error_strings() -> Result<()> {
    let f = Fixture::filesystem().await?;
    let r = search(&f).await?;
    let now = time::OffsetDateTime::now_utc();
    let id = f
        .harness
        .references()
        .issue(&scope(&f.a), &r.hits[0].citation.reference, now)?;
    *f.registry.0.lock().unwrap() =
        std::sync::Arc::new(zen_agent_adapters::StaticKnowledgeBackendRegistry::new(
            vec![zen_agent_adapters::KnowledgeBackendRegistration {
                descriptor: f.descriptor.clone(),
                retriever: std::sync::Arc::new(ExplicitChanged),
            }],
            vec![],
        ));
    assert_eq!(
        reason(
            f.harness
                .fetch(
                    &f.a,
                    &json!({"reference_id":id}).to_string(),
                    Fixture::deadline(),
                    now
                )
                .await
        ),
        "knowledge.resource_changed"
    );
    Ok(())
}

fn scope(c: &zen_agent_ports::ToolExecutionContext) -> RetrievalScope {
    RetrievalScope::from_context(c).unwrap()
}
async fn search(f: &Fixture) -> Result<zen_agent_app::KnowledgeSearchResponse> {
    Ok(f.harness
        .search(&f.a, r#"{"query":"知识库"}"#, Fixture::deadline())
        .await?)
}
fn reason<T>(r: Result<T, RetrievalError>) -> String {
    r.err().expect("must reject").reason_code().into()
}

#[tokio::test]
async fn actual_search_reference_fetch_preserves_identity_and_limits_output() -> Result<()> {
    let f = Fixture::filesystem().await?;
    let result = search(&f).await?;
    let now = time::OffsetDateTime::now_utc();
    let p = project_knowledge_search(&f.harness.references(), &scope(&f.a), &result, 65536, now)?;
    let value = p.commit(now)?;
    let id = value["hits"][0]["reference_id"].as_str().unwrap();
    assert_eq!(uuid::Uuid::parse_str(id)?.get_version_num(), 4);
    let input = json!({"reference_id":id,"max_bytes":4}).to_string();
    let doc = f
        .harness
        .fetch(&f.a, &input, Fixture::deadline(), now)
        .await?;
    assert_eq!(
        doc["citation"],
        serde_json::to_value(&result.hits[0].citation)?
    );
    assert_eq!(
        doc["freshness"],
        serde_json::to_value(&result.hits[0].freshness)?
    );
    assert!(doc["content"].as_str().unwrap().len() <= 4);
    assert_eq!(doc["content_truncated"], true);
    assert_eq!(f.fetches(), 1);
    Ok(())
}
#[tokio::test]
async fn random_other_scope_expired_and_restart_handles_have_zero_fetch() -> Result<()> {
    let f = Fixture::filesystem().await?;
    let r = search(&f).await?;
    let now = time::OffsetDateTime::now_utc();
    let id = f
        .harness
        .references()
        .issue(&scope(&f.a), &r.hits[0].citation.reference, now)?;
    for (c, id, at) in [
        (&f.b, id.clone(), now),
        (&f.a, uuid::Uuid::new_v4().to_string(), now),
        (&f.a, id.clone(), now + time::Duration::minutes(15)),
    ] {
        assert_eq!(
            reason(
                f.harness
                    .fetch(
                        c,
                        &json!({"reference_id":id}).to_string(),
                        Fixture::deadline(),
                        at
                    )
                    .await
            ),
            "knowledge.reference_unavailable"
        );
    }
    assert_eq!(
        reason(KnowledgeReferenceStore::default().resolve(&scope(&f.a), &id, now)),
        "knowledge.reference_unavailable"
    );
    assert_eq!(f.fetches(), 0);
    Ok(())
}
#[tokio::test]
async fn issued_handle_rechecks_disabled_removed_unsupported_and_trust_before_fetch() -> Result<()>
{
    let f = Fixture::filesystem().await?;
    let r = search(&f).await?;
    let now = time::OffsetDateTime::now_utc();
    let id = f
        .harness
        .references()
        .issue(&scope(&f.a), &r.hits[0].citation.reference, now)?;
    for n in 0..5 {
        let mut d = f.descriptor.clone();
        match n {
            0 => d.policy.enabled = false,
            1 => d.backend_id = KnowledgeBackendId::new("remote")?,
            2 => {
                d.location = KnowledgeBackendLocation::Endpoint(KnowledgeUri::new(
                    "https://example.invalid",
                )?)
            }
            3 => d.access_policy.allow_network = true,
            _ => {
                d.trust_policy_id = Some(ExternalSourceTrustPolicyId::new_for_test(
                    "00000000-0000-0000-0000-000000000001",
                )?)
            }
        };
        f.replace(vec![d]);
        let e = reason(
            f.harness
                .fetch(
                    &f.a,
                    &json!({"reference_id":id}).to_string(),
                    Fixture::deadline(),
                    now,
                )
                .await,
        );
        assert_eq!(
            e,
            if n == 2 || n == 3 {
                "knowledge.backend_unsupported"
            } else {
                "knowledge.scope_denied"
            }
        );
    }
    assert_eq!(f.fetches(), 0);
    Ok(())
}
#[tokio::test]
async fn actual_changed_file_none_is_reference_unavailable_new_search_can_fetch() -> Result<()> {
    let f = Fixture::filesystem().await?;
    let r = search(&f).await?;
    let now = time::OffsetDateTime::now_utc();
    let id = f
        .harness
        .references()
        .issue(&scope(&f.a), &r.hits[0].citation.reference, now)?;
    std::fs::write(
        f.temp.path().join("docs/guide.md"),
        "# Guide\n知识库 新的内容 agent\n",
    )?;
    assert_eq!(
        reason(
            f.harness
                .fetch(
                    &f.a,
                    &json!({"reference_id":id}).to_string(),
                    Fixture::deadline(),
                    now
                )
                .await
        ),
        "knowledge.reference_unavailable"
    );
    let fresh = search(&f).await?;
    assert_ne!(
        fresh.hits[0].citation.reference.content_digest,
        r.hits[0].citation.reference.content_digest
    );
    let id = f
        .harness
        .references()
        .issue(&scope(&f.a), &fresh.hits[0].citation.reference, now)?;
    let doc = f
        .harness
        .fetch(
            &f.a,
            &json!({"reference_id":id}).to_string(),
            Fixture::deadline(),
            now,
        )
        .await?;
    assert!(doc["content"].as_str().unwrap().contains("新的内容"));
    assert_eq!(f.fetches(), 2);
    Ok(())
}
#[tokio::test]
async fn reference_store_has_fixed_ttl_session_lru_and_revocation() -> Result<()> {
    let f = Fixture::filesystem().await?;
    let r = search(&f).await?;
    let now = time::OffsetDateTime::now_utc();
    let store = KnowledgeReferenceStore::default();
    let a = scope(&f.a);
    let b = scope(&f.b);
    let mut ids = vec![];
    for _ in 0..128 {
        ids.push(store.issue(&a, &r.hits[0].citation.reference, now)?);
    }
    store.resolve(&a, &ids[0], now + time::Duration::minutes(1))?;
    store.issue(
        &a,
        &r.hits[0].citation.reference,
        now + time::Duration::minutes(1),
    )?;
    assert_eq!(store.usage().handles, 128);
    assert!(store.resolve(&a, &ids[1], now).is_err());
    assert!(store.resolve(&a, &ids[0], now).is_ok());
    let other = store.issue(&b, &r.hits[0].citation.reference, now)?;
    assert!(store
        .resolve(&a, &ids[0], now + time::Duration::minutes(15))
        .is_err());
    store.revoke_session(&a);
    assert!(
        store.resolve(&b, &other, now).is_err(),
        "fixed TTL purge happened globally"
    );
    let other = store.issue(&b, &r.hits[0].citation.reference, now)?;
    store.revoke_session(&a);
    assert!(store.resolve(&b, &other, now).is_ok());
    Ok(())
}
#[tokio::test]
async fn reference_store_global_count_and_metadata_byte_limits_evict_before_growth() -> Result<()> {
    let f = Fixture::filesystem().await?;
    let r = search(&f).await?;
    let now = time::OffsetDateTime::now_utc();
    let store = KnowledgeReferenceStore::default();
    let reference = &r.hits[0].citation.reference;
    let first = store.issue(&scope(&f.a), reference, now)?;
    for n in 0..2048 {
        let mut c = f.a.clone();
        c.session_id = format!("session-{}", n / 128);
        store.issue(&scope(&c), reference, now)?;
    }
    assert_eq!(store.usage().handles, 2048);
    assert!(store.resolve(&scope(&f.a), &first, now).is_err());
    let store = KnowledgeReferenceStore::default();
    let mut big = reference.clone();
    big.uri = Some(KnowledgeUri::new("\"".repeat(2048))?);
    let first = store.issue(&scope(&f.a), &big, now)?;
    for _ in 0..127 {
        store.issue(&scope(&f.a), &big, now)?;
    }
    assert!(store.usage().handles < 128);
    assert!(store.usage().bytes <= 1048576);
    assert!(store.resolve(&scope(&f.a), &first, now).is_err());
    for n in 0..2048 {
        let mut c = f.a.clone();
        c.session_id = format!("session-{}", n / 128);
        store.issue(&scope(&c), &big, now)?;
    }
    assert!(store.usage().handles < 2048);
    assert!(store.usage().bytes <= 16777216);
    Ok(())
}
#[tokio::test]
async fn projection_publishes_only_retained_hits_and_drop_rolls_back_its_own_handles() -> Result<()>
{
    let f = Fixture::filesystem().await?;
    let mut r = search(&f).await?;
    let now = time::OffsetDateTime::now_utc();
    let store = KnowledgeReferenceStore::default();
    let a = scope(&f.a);
    let old = store.issue(&a, &r.hits[0].citation.reference, now)?;
    r.hits[0].excerpt = KnowledgeExcerpt::new("中\"\\".repeat(1000))?;
    assert_eq!(
        reason(project_knowledge_search(&store, &a, &r, 4096, now)),
        "retrieval.output_budget_too_small"
    );
    assert_eq!(store.usage().handles, 1);
    let p = project_knowledge_search(&store, &a, &r, 65536, now)?;
    let id = p.value()["hits"][0]["reference_id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        store.resolve(&a, &id, now).is_err(),
        "prepared handle must be private"
    );
    drop(p);
    assert_eq!(store.usage().handles, 1);
    assert!(store.resolve(&a, &old, now).is_ok());
    r.hits[0].excerpt = KnowledgeExcerpt::new("x".repeat(1800))?;
    r.hits = vec![r.hits[0].clone(); 3];
    let p = project_knowledge_search(&store, &a, &r, 4096, now)?;
    assert!(serde_json::to_vec(p.value())?.len() <= 4096);
    let count = p.value()["hits"].as_array().unwrap().len();
    assert!(count > 0 && count < 3);
    let v = p.commit(now)?;
    assert_eq!(store.usage().handles, 1 + count);
    assert_eq!(v["partial_reason"], "output_limit");
    Ok(())
}
#[tokio::test]
async fn abandoned_or_expired_prepared_references_cannot_publish_and_other_handles_survive(
) -> Result<()> {
    let f = Fixture::filesystem().await?;
    let r = search(&f).await?;
    let now = time::OffsetDateTime::now_utc();
    let store = KnowledgeReferenceStore::default();
    let a = scope(&f.a);
    let p = project_knowledge_search(&store, &a, &r, 65536, now)?;
    assert!(p.commit(now + time::Duration::minutes(15)).is_err());
    assert_eq!(store.usage().handles, 0);
    let old = store.issue(&a, &r.hits[0].citation.reference, now)?;
    let p = project_knowledge_search(&store, &a, &r, 65536, now)?;
    let store2 = store.clone();
    let task = tokio::spawn(async move {
        let _p = p;
        std::future::pending::<()>().await;
    });
    tokio::task::yield_now().await;
    task.abort();
    let _ = task.await;
    assert_eq!(store2.usage().handles, 1);
    assert!(store2.resolve(&a, &old, now).is_ok());
    Ok(())
}
#[tokio::test]
async fn knowledge_fetch_projection_preserves_full_digest_with_utf8_and_json_budget() -> Result<()>
{
    let f = Fixture::filesystem().await?;
    let r = search(&f).await?;
    let reference = r.hits[0].citation.reference.clone();
    let mut doc = f.retriever.inner.fetch(reference.clone()).await?.unwrap();
    doc.content = KnowledgeDocumentContent::new("中\"\\\n".repeat(8000))?;
    for max in [4, 32768] {
        for budget in [4096, 65536] {
            let v = project_knowledge_fetch(&doc, max, budget)?;
            assert!(serde_json::to_vec(&v)?.len() <= budget);
            let text = v["content"].as_str().unwrap();
            assert!(!text.is_empty() && text.len() <= max);
            assert!(doc.content.as_str().starts_with(text));
            assert_eq!(v["citation"], serde_json::to_value(&doc.citation)?);
            assert_eq!(v["content_truncated"], true);
            assert_eq!(v["returned_bytes"], text.len());
        }
    }
    let mut invalid = serde_json::to_value(&doc)?;
    invalid["content"] = json!("x".repeat(65537));
    let invalid: KnowledgeDocument = serde_json::from_value(invalid)?;
    assert_eq!(
        reason(project_knowledge_fetch(&invalid, 32768, 65536)),
        "knowledge.backend_response_limit"
    );
    Ok(())
}
#[tokio::test]
async fn knowledge_fetch_expired_deadline_and_invalid_parameters_never_fetch() -> Result<()> {
    let f = Fixture::filesystem().await?;
    let r = search(&f).await?;
    let now = time::OffsetDateTime::now_utc();
    let id = f
        .harness
        .references()
        .issue(&scope(&f.a), &r.hits[0].citation.reference, now)?;
    assert_eq!(
        reason(
            f.harness
                .fetch(
                    &f.a,
                    &json!({"reference_id":id}).to_string(),
                    now - time::Duration::seconds(1),
                    now
                )
                .await
        ),
        "knowledge.timeout"
    );
    for input in [
        json!({"reference_id":id,"max_bytes":3}),
        json!({"reference_id":id,"max_bytes":32769}),
        json!({"reference_id":id,"uri":"file:///fake"}),
    ] {
        assert!(f
            .harness
            .fetch(&f.a, &input.to_string(), Fixture::deadline(), now)
            .await
            .is_err());
    }
    assert_eq!(f.fetches(), 0);
    Ok(())
}
use support::RetrievalFixture as Fixture;
use zen_agent_domain::*;

#[tokio::test]
async fn real_filesystem_tool_query_preserves_chinese_english_and_source_filters() -> Result<()> {
    let f = Fixture::filesystem().await?;
    for query in ["知识库", "agent", "知识库 agent"] {
        let r = f
            .harness
            .search(
                &f.a,
                &json!({"query":query}).to_string(),
                Fixture::deadline(),
            )
            .await?;
        assert_eq!(r.hits.len(), 1, "{query}");
        assert!(r.hits[0]
            .citation
            .reference
            .uri
            .as_ref()
            .unwrap()
            .as_str()
            .contains("guide.md"));
        let source = r.hits[0].citation.reference.source_id.as_str();
        let filtered = f
            .harness
            .search(
                &f.a,
                &json!({"query":query,"backend_ids":["docs"],"source_ids":[source],"top_k":1})
                    .to_string(),
                Fixture::deadline(),
            )
            .await?;
        assert_eq!(r.hits[0], filtered.hits[0]);
    }
    let r = f
        .harness
        .search(&f.a, r#"{"query":"missing-term"}"#, Fixture::deadline())
        .await?;
    assert!(r.hits.is_empty());
    assert_eq!(r.diagnostics.state, KnowledgeSearchState::ZeroMatch);
    let queries = f.retriever.queries.lock().unwrap();
    assert_eq!(f.a.authorization_root, f.temp.path().canonicalize()?);
    assert!(queries
        .iter()
        .all(|q| q.scope.origin() == KnowledgeRequestOrigin::Prompt
            && q.scope.session_id().unwrap().0.to_string() == f.a.session_id
            && q.scope.workspace_id().0 == f.a.workspace_id
            && q.scope.authorization_root() == f.a.authorization_root));
    Ok(())
}
#[tokio::test]
async fn forged_workspace_root_or_unknown_session_cannot_use_real_retriever() -> Result<()> {
    let f = Fixture::filesystem().await?;
    for n in 0..4 {
        let mut c = f.a.clone();
        match n {
            0 => c.workspace_id = "operator-workspace".into(),
            1 => c.authorization_root = f.temp.path().join("docs"),
            2 => c.authorization_root = f.temp.path().parent().unwrap().to_path_buf(),
            _ => c.session_id = uuid::Uuid::new_v4().to_string(),
        };
        let e = f
            .harness
            .search(&c, r#"{"query":"知识库"}"#, Fixture::deadline())
            .await
            .unwrap_err();
        assert_eq!(e.reason_code(), "knowledge.scope_denied");
    }
    assert_eq!(f.searches(), 0);
    Ok(())
}
#[tokio::test]
async fn explicit_out_of_scope_and_unknown_backend_fail_without_silent_intersection() -> Result<()>
{
    let f = Fixture::filesystem().await?;
    let mut outside = f.descriptor.clone();
    outside.backend_id = KnowledgeBackendId::new("operator-only")?;
    f.replace(vec![f.descriptor.clone(), outside]);
    for ids in [
        json!(["operator-only"]),
        json!(["docs", "operator-only"]),
        json!(["missing"]),
    ] {
        let e = f
            .harness
            .search(
                &f.a,
                &json!({"query":"agent","backend_ids":ids}).to_string(),
                Fixture::deadline(),
            )
            .await
            .unwrap_err();
        assert_eq!(e.reason_code(), "knowledge.scope_denied");
    }
    assert_eq!(f.searches(), 0);
    Ok(())
}
#[tokio::test]
async fn explicit_remote_or_external_capability_is_unsupported_default_uses_local_only(
) -> Result<()> {
    let f = Fixture::filesystem().await?;
    let mut remote = f.descriptor.clone();
    remote.backend_id = KnowledgeBackendId::new("remote")?;
    remote.location =
        KnowledgeBackendLocation::Endpoint(KnowledgeUri::new("https://example.invalid")?);
    f.replace(vec![f.descriptor.clone(), remote]);
    let r = f
        .harness
        .search(&f.a, r#"{"query":"agent"}"#, Fixture::deadline())
        .await?;
    assert_eq!(r.diagnostics.selected_backend_count, 1);
    assert_eq!(f.searches(), 1);
    let e = f
        .harness
        .search(
            &f.a,
            r#"{"query":"agent","backend_ids":["remote"]}"#,
            Fixture::deadline(),
        )
        .await
        .unwrap_err();
    assert_eq!(e.reason_code(), "knowledge.backend_unsupported");
    assert_eq!(f.searches(), 1);
    for network in [true, false] {
        let mut d = f.descriptor.clone();
        d.access_policy.allow_network = network;
        d.access_policy.allow_local_process = !network;
        f.replace(vec![d]);
        let e = f
            .harness
            .search(
                &f.a,
                r#"{"query":"agent","backend_ids":["docs"]}"#,
                Fixture::deadline(),
            )
            .await
            .unwrap_err();
        assert_eq!(e.reason_code(), "knowledge.backend_unsupported");
    }
    assert_eq!(f.searches(), 1);
    Ok(())
}
#[tokio::test]
async fn expired_tool_deadline_has_zero_search_and_future_deadline_is_capped_at_five_seconds(
) -> Result<()> {
    let f = Fixture::filesystem().await?;
    let start = time::OffsetDateTime::now_utc();
    let e = f
        .harness
        .search(
            &f.a,
            r#"{"query":"agent"}"#,
            start - time::Duration::seconds(1),
        )
        .await
        .unwrap_err();
    assert_eq!(e.reason_code(), "knowledge.timeout");
    assert_eq!(f.searches(), 0);
    f.harness
        .search(&f.a, r#"{"query":"agent"}"#, Fixture::deadline())
        .await?;
    assert!(
        f.retriever.queries.lock().unwrap()[0].deadline
            <= time::OffsetDateTime::now_utc() + time::Duration::seconds(5)
    );
    Ok(())
}
#[tokio::test]
async fn invalid_tool_input_is_rejected_before_real_backend() -> Result<()> {
    let f = Fixture::filesystem().await?;
    for input in [
        r#"{"query":"agent","backend_ids":["docs","docs"]}"#,
        r#"{"query":"agent","source_ids":["bad id"]}"#,
        r#"{"query":"agent","authorization_root":"C:/"}"#,
        r#"{"query":"agent","top_k":21}"#,
    ] {
        assert!(f
            .harness
            .search(&f.a, input, Fixture::deadline())
            .await
            .is_err());
    }
    assert_eq!(f.searches(), 0);
    Ok(())
}
