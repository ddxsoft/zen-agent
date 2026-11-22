use anyhow::Result;
use serde_json::{json, Value};
use std::sync::Arc;
use zen_agent_domain::{
    KnowledgeBackendFailure, KnowledgeBackendFailureKind as Kind, KnowledgeMetadata,
    KnowledgeSearchState, KnowledgeSourceId,
};
#[path = "support/zenkb_http.rs"]
mod support;
use support::HttpCase;
fn kind(error: &anyhow::Error) -> Kind {
    error
        .downcast_ref::<KnowledgeBackendFailure>()
        .unwrap()
        .kind
}
fn second_hit(mut hit: Value) -> Value {
    let document = "77777777-7777-4777-8777-777777777777";
    hit["document_id"] = json!(document);
    hit["citation"]["document_id"] = json!(document);
    hit["citation"]["version_uri"] = json!(format!(
        "zenkb://{}/documents/{document}/revisions/{}#chunk={}",
        support::INSTANCE,
        support::REVISION,
        support::CHUNK
    ));
    hit["rank"] = json!(3);
    hit
}

#[tokio::test]
async fn search_keeps_full_hash_native_rank_and_private_token() -> Result<()> {
    let case = HttpCase::start().await?;
    let result = case.retriever().search(case.query()).await?;
    assert_eq!(result.hits.len(), 1);
    let hit = &result.hits[0];
    assert_eq!(hit.citation.reference, case.reference());
    assert_eq!(hit.excerpt.as_str(), "质保维修 ZK-2048 有效期两年。");
    assert_eq!(hit.relevance.backend_rank, 1);
    assert!(hit.relevance.score_millis.is_none());
    assert!(hit.freshness.updated_at.is_none());
    assert!(!serde_json::to_string(&result)?
        .contains(support::citation()["reference"].as_str().unwrap()));
    let requests = case.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[1].method, "POST");
    assert_eq!(
        requests[1].body["collection_ids"],
        json!([support::COLLECTION])
    );
    assert!(requests[1].body["deadline_ms"].as_u64().unwrap() <= 5000);
    case.close().await
}

#[tokio::test]
async fn source_filter_metadata_and_local_limits_are_validated_before_network() -> Result<()> {
    let case = HttpCase::start().await?;
    for mode in 0..4 {
        let mut query = case.query();
        match mode {
            0 => {
                query.source_ids = vec![KnowledgeSourceId::new(
                    "99999999-9999-4999-8999-999999999999",
                )?]
            }
            1 => {
                query.metadata_filter =
                    KnowledgeMetadata::try_from_iter([("filter", "not-supported")])?
            }
            2 => query.top_k = 21,
            _ => query.token_budget = 8193,
        }
        let error = case.retriever().search(query).await.unwrap_err();
        assert_eq!(
            kind(&error),
            if mode == 1 {
                Kind::UnsupportedFilter
            } else {
                Kind::ScopeDenied
            }
        );
        assert_eq!(case.request_count(), 0);
    }
    let mut query = case.query();
    query.source_ids = vec![KnowledgeSourceId::new(support::COLLECTION)?];
    case.retriever().search(query).await?;
    assert_eq!(
        case.requests()[1].body["collection_ids"],
        json!([support::COLLECTION])
    );
    case.close().await
}

#[tokio::test]
async fn current_server_limits_are_checked_before_sending_the_search() -> Result<()> {
    for mode in 0..2 {
        let case = HttpCase::start().await?;
        let mut caps = case.capabilities_fixture();
        if mode == 0 {
            caps["limits"]["max_top_k"] = json!(1);
        } else {
            caps["limits"]["query_bytes"] = json!(1);
        }
        case.enqueue_capabilities(200, caps);
        let error = case.retriever().search(case.query()).await.unwrap_err();
        assert_eq!(kind(&error), Kind::ScopeDenied);
        assert_eq!(case.request_count(), 1);
        case.close().await?;
    }
    Ok(())
}

#[tokio::test]
async fn no_match_and_explicit_degraded_empty_hits_remain_different() -> Result<()> {
    let case = HttpCase::start().await?;
    let mut payload = case.search_fixture();
    payload["hits"] = json!([]);
    payload["status"] = json!("no_match");
    case.enqueue_search(200, payload);
    let result = case.retriever().search(case.query()).await?;
    assert_eq!(result.diagnostics.state, KnowledgeSearchState::ZeroMatch);
    case.close().await?;
    let case = HttpCase::start().await?;
    let mut cfg = (*case.config).clone();
    cfg.allow_degraded = true;
    let mut payload = case.search_fixture();
    payload["hits"] = json!([]);
    payload["status"] = json!("degraded");
    payload["warnings"] =
        json!([{"code":"semantic_unavailable","message":"sensitive untrusted message"}]);
    case.enqueue_search(200, payload);
    let result = case
        .retriever_for(Arc::new(cfg))
        .search(case.query())
        .await?;
    assert_eq!(result.diagnostics.state, KnowledgeSearchState::Degraded);
    assert!(!serde_json::to_string(&result)?.contains("sensitive untrusted message"));
    case.close().await
}

#[tokio::test]
async fn search_failures_are_never_zero_match_or_accepted_degradation() -> Result<()> {
    for (status, code, expected) in [
        (401, "authentication_required", Kind::Authentication),
        (403, "scope_denied", Kind::ScopeDenied),
        (409, "index_not_ready", Kind::IndexNotReady),
        (429, "capacity_exceeded", Kind::CapacityExceeded),
        (503, "model_unavailable", Kind::ModelUnavailable),
        (504, "deadline_exceeded", Kind::Timeout),
    ] {
        let case = HttpCase::start().await?;
        case.enqueue_search(status, support::error(code));
        let error = case.retriever().search(case.query()).await.unwrap_err();
        assert_eq!(kind(&error), expected);
        assert_eq!(case.request_count(), 2);
        case.close().await?;
    }
    let case = HttpCase::start().await?;
    let mut payload = case.search_fixture();
    payload["status"] = json!("degraded");
    payload["warnings"] = json!([{"code":"semantic_unavailable","message":"unavailable"}]);
    case.enqueue_search(200, payload);
    assert_eq!(
        kind(&case.retriever().search(case.query()).await.unwrap_err()),
        Kind::IndexNotReady
    );
    case.close().await
}

#[tokio::test]
async fn inconsistent_identity_rank_and_version_are_rejected_as_a_whole() -> Result<()> {
    for mode in 0..5 {
        let case = HttpCase::start().await?;
        let mut payload = case.search_fixture();
        match mode {
            0 => {
                payload["hits"][0]["citation"]["document_id"] =
                    json!("77777777-7777-4777-8777-777777777777")
            }
            1 => {
                payload["hits"][0]["citation"]["version_uri"] =
                    json!("https://attacker.invalid/latest")
            }
            2 => payload["hits"][0]["rank"] = json!(0),
            3 => {
                let first = payload["hits"][0].clone();
                payload["hits"].as_array_mut().unwrap().push(first);
            }
            _ => {
                let mut second = second_hit(payload["hits"][0].clone());
                second["rank"] = json!(1);
                payload["hits"].as_array_mut().unwrap().push(second);
            }
        }
        case.enqueue_search(200, payload);
        assert_eq!(
            kind(&case.retriever().search(case.query()).await.unwrap_err()),
            Kind::InvalidResponse
        );
        case.close().await?;
    }
    Ok(())
}

#[tokio::test]
async fn display_truncation_is_utf8_safe_and_does_not_rehash_the_excerpt() -> Result<()> {
    let case = HttpCase::start().await?;
    let mut payload = case.search_fixture();
    payload["hits"][0]["title"] = json!("中文标题".repeat(200));
    payload["hits"][0]["text"] = json!("质保文".repeat(3000));
    payload["hits"][0]["truncated"] = json!(true);
    case.enqueue_search(200, payload);
    let result = case.retriever().search(case.query()).await?;
    let hit = &result.hits[0];
    assert!(hit.excerpt.as_str().len() <= 16384);
    assert!(hit.citation.title.as_str().len() <= 512);
    assert_eq!(
        hit.citation.reference.content_digest,
        case.reference().content_digest
    );
    assert_eq!(
        hit.metadata
            .as_map()
            .get("title_truncated")
            .map(String::as_str),
        Some("true")
    );
    assert_eq!(
        hit.metadata
            .as_map()
            .get("excerpt_truncated")
            .map(String::as_str),
        Some("true")
    );
    case.close().await
}

#[tokio::test]
async fn serialized_identity_metadata_and_escaping_count_toward_result_budget() -> Result<()> {
    let case = HttpCase::start().await?;
    let mut cfg = (*case.config).clone();
    cfg.max_result_bytes = 2200;
    let mut payload = case.search_fixture();
    payload["hits"][0]["text"] = json!("\"\\ ".repeat(100));
    payload["hits"][0]["truncated"] = json!(true);
    let second = second_hit(payload["hits"][0].clone());
    payload["hits"].as_array_mut().unwrap().push(second);
    case.enqueue_search(200, payload);
    let result = case
        .retriever_for(Arc::new(cfg))
        .search(case.query())
        .await?;
    assert!(serde_json::to_vec(&result)?.len() <= 2200);
    assert_eq!(result.hits.len(), 1);
    assert_eq!(result.diagnostics.candidate_count, 2);
    assert!(result.diagnostics.truncated);
    case.close().await?;
    let case = HttpCase::start().await?;
    let mut cfg = (*case.config).clone();
    cfg.max_result_bytes = 1;
    assert_eq!(
        kind(
            &case
                .retriever_for(Arc::new(cfg))
                .search(case.query())
                .await
                .unwrap_err()
        ),
        Kind::ResponseLimit
    );
    case.close().await
}

#[tokio::test]
async fn current_raw_response_limit_is_enforced_before_reading_the_body() -> Result<()> {
    let case = HttpCase::start().await?;
    let mut caps = case.capabilities_fixture();
    caps["limits"]["search_response_bytes"] = json!(100);
    case.enqueue_capabilities(200, caps);
    let gate = Arc::new(support::ResponseGate::default());
    let mut response = support::Response::json(200, case.search_fixture());
    response.gate = Some((false, gate.clone()));
    case.enqueue("/api/v1/search", response);
    let retriever = case.retriever();
    let query = case.query();
    let operation = tokio::spawn(async move { retriever.search(query).await });
    tokio::time::timeout(std::time::Duration::from_secs(2), gate.started.notified()).await?;
    let error = operation.await?.unwrap_err();
    assert_eq!(kind(&error), Kind::ResponseLimit);
    tokio::time::timeout(std::time::Duration::from_secs(2), gate.closed.notified()).await?;
    assert_eq!(case.request_count(), 2);
    case.close().await
}
#[tokio::test]
async fn contract_three_ranking_metadata_matches_actual_backend() -> Result<()> {
    for method in ["rrf", "model_rerank"] {
        let case = HttpCase::start().await?;
        let mut payload = case.search_fixture();
        let identity = if method == "rrf" {
            json!(null)
        } else {
            json!({"source":"catalog","model_name":"cohere-test","protocol":"cohere_rerank","adapter_version":"1","score_kind":"cohere_relevance_score","model_id":support::DOCUMENT,"model_revision_id":support::REVISION,"model_revision":2,"mutable_remote":true})
        };
        payload["ranking_method"] = json!(method);
        payload["reranker"] = identity.clone();
        payload["hits"][0]["ranking_method"] = json!(method);
        payload["hits"][0]["reranker"] = identity;
        payload["hits"][0]["rerank_score"] = if method == "rrf" {
            json!(null)
        } else {
            json!(0.75)
        };
        case.enqueue_search(200, payload);
        let result = case.retriever().search(case.query()).await?;
        let metadata = result.hits[0].metadata.as_map();
        assert_eq!(metadata["ranking_method"], method);
        assert_eq!(
            metadata.contains_key("rerank_score"),
            method == "model_rerank"
        );
        if method == "model_rerank" {
            assert_eq!(metadata["reranker_model_name"], "cohere-test");
            assert_eq!(metadata["reranker_model_revision"], "2");
        }
        assert!(!metadata.contains_key("generated_description"));
        case.close().await?;
    }
    // Vision generated_description flag must propagate to hit metadata and reject citation mismatch.
    let case = HttpCase::start().await?;
    let mut payload = case.search_fixture();
    payload["ranking_method"] = json!("rrf");
    payload["reranker"] = json!(null);
    payload["hits"][0]["ranking_method"] = json!("rrf");
    payload["hits"][0]["rerank_score"] = json!(null);
    payload["hits"][0]["reranker"] = json!(null);
    payload["hits"][0]["locator"]["generated_description"] = json!(true);
    payload["hits"][0]["citation"]["locator"]["generated_description"] = json!(true);
    case.enqueue_search(200, payload);
    let result = case.retriever().search(case.query()).await?;
    assert_eq!(
        result.hits[0].metadata.as_map().get("generated_description").map(String::as_str),
        Some("true")
    );
    case.close().await?;
    Ok(())
}
