#[path = "support/v0221_knowledge.rs"]
mod support;
use anyhow::Result;
use serde_json::json;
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
    assert!(queries
        .iter()
        .all(|q| q.scope.origin() == KnowledgeRequestOrigin::Prompt
            && q.scope.session_id().unwrap().0.to_string() == f.a.session_id));
    Ok(())
}
#[tokio::test]
async fn forged_workspace_root_or_unknown_session_cannot_use_real_retriever() -> Result<()> {
    let f = Fixture::filesystem().await?;
    for n in 0..3 {
        let mut c = f.a.clone();
        match n {
            0 => c.workspace_id = "operator-workspace".into(),
            1 => c.authorization_root = f.temp.path().join("docs"),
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
