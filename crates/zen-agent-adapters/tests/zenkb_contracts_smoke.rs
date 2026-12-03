#[path = "support/zenkb_http.rs"]
mod support;
use serde_json::json;
use zen_agent_adapters::{
    validate_zenkb_contract_version, ZenKbCapabilities, ZenKbErrorEnvelope, ZenKbResolveResponse,
    ZenKbSearchResponse,
};
use zen_agent_domain::{KnowledgeBackendFailure, KnowledgeBackendFailureKind, KnowledgeReasonCode};

#[test]
fn accepts_minor_versions_and_rejects_other_contracts() {
    for version in ["2.0", "2.1", "2.23"] {
        assert!(
            validate_zenkb_contract_version(version).is_ok(),
            "{version}"
        );
    }
    for version in ["", "1.0", "v2", "2", "2.0.0", "2.-1", "2.a", "2."] {
        assert!(
            validate_zenkb_contract_version(version).is_err(),
            "{version}"
        );
    }
}
#[test]
fn reads_real_wire_fields_and_ignores_additive_optional_fields() -> anyhow::Result<()> {
    let mut fixture = support::search_fixture();
    fixture["future_optional"] = json!({"added":true});
    let response: ZenKbSearchResponse = serde_json::from_value(fixture)?;
    response.validate()?;
    assert_eq!(response.hits.len(), 1);
    assert_eq!(response.hits[0].citation.reference.len(), 1039);
    let capabilities: ZenKbCapabilities = serde_json::from_value(support::capabilities_fixture())?;
    capabilities.validate()?;
    let resolved: ZenKbResolveResponse = serde_json::from_value(support::resolve_fixture())?;
    resolved.validate()?;
    Ok(())
}
#[test]
fn missing_required_fields_and_wrong_enums_are_rejected() {
    let mut missing_score = support::search_fixture();
    missing_score["hits"][0]
        .as_object_mut()
        .unwrap()
        .remove("rerank_score");
    assert!(serde_json::from_value::<ZenKbSearchResponse>(missing_score).is_err());
    for field in [
        "request_id",
        "index_generation",
        "status",
        "duration_ms",
        "warnings",
        "truncated",
        "hits",
    ] {
        let mut fixture = support::search_fixture();
        fixture.as_object_mut().unwrap().remove(field);
        assert!(
            serde_json::from_value::<ZenKbSearchResponse>(fixture).is_err(),
            "{field}"
        );
    }
    let mut fixture = support::search_fixture();
    fixture["status"] = json!("success");
    assert!(serde_json::from_value::<ZenKbSearchResponse>(fixture).is_err());
    let mut fixture = support::search_fixture();
    fixture["hits"][0]["ranking_method"] = json!("confidence");
    assert!(serde_json::from_value::<ZenKbSearchResponse>(fixture).is_err());
    let mut fixture = support::search_fixture();
    fixture["hits"][0]["text_hash"] = json!("short");
    assert!(serde_json::from_value::<ZenKbSearchResponse>(fixture)
        .map_or(true, |r| r.validate().is_err()));
}
#[test]
fn rejects_invalid_locator_identity_and_result_semantics() {
    let mut fixtures = Vec::new();
    let mut f = support::search_fixture();
    f["hits"][0]["locator"]["end_char"] = json!(0);
    fixtures.push(f);
    let mut f = support::search_fixture();
    f["hits"][0]["citation"]["document_id"] = json!(support::COLLECTION);
    fixtures.push(f);
    let mut f = support::search_fixture();
    f["hits"][0]["rank"] = json!(0);
    fixtures.push(f);
    let mut f = support::search_fixture();
    f["duration_ms"] = json!(-1.0);
    fixtures.push(f);
    let mut f = support::search_fixture();
    f["status"] = json!("no_match");
    fixtures.push(f);
    let mut f = support::search_fixture();
    f["status"] = json!("degraded");
    fixtures.push(f);
    let mut f = support::search_fixture();
    f["hits"][0]["locator"]["page_start"] = json!(1);
    fixtures.push(f);
    for f in fixtures {
        assert!(serde_json::from_value::<ZenKbSearchResponse>(f)
            .map_or(true, |r| r.validate().is_err()));
    }
    let overflow = serde_json::to_string(&support::search_fixture())
        .unwrap()
        .replacen("\"duration_ms\":1.0", "\"duration_ms\":1e999", 1);
    assert!(overflow.contains("1e999"));
    assert!(serde_json::from_str::<ZenKbSearchResponse>(&overflow).is_err());
}
#[test]
fn readiness_cannot_claim_ready_without_implementation() -> anyhow::Result<()> {
    let mut f = support::capabilities_fixture();
    f["features"]["search"]["implemented"] = json!(false);
    assert!(serde_json::from_value::<ZenKbCapabilities>(f)?
        .validate()
        .is_err());
    Ok(())
}
#[test]
fn error_envelope_requires_generic_error_shape() {
    let valid = json!({"request_id":"fixture-error","error":{"code":"scope_denied","message":"不允许此操作","retryable":false}});
    assert!(serde_json::from_value::<ZenKbErrorEnvelope>(valid).is_ok());
    let invalid = json!({"request_id":"fixture-error","error":{"code":"secret-arbitrary-code","message":"private","retryable":false}});
    assert!(serde_json::from_value::<ZenKbErrorEnvelope>(invalid).is_err());
}
#[test]
fn typed_failure_preserves_classification_and_redacts_untrusted_context() {
    for (kind, reason) in [
        (
            KnowledgeBackendFailureKind::Authentication,
            KnowledgeReasonCode::BackendCredentialMissing,
        ),
        (
            KnowledgeBackendFailureKind::ScopeDenied,
            KnowledgeReasonCode::BackendTrustBlocked,
        ),
        (
            KnowledgeBackendFailureKind::Timeout,
            KnowledgeReasonCode::BackendTimeout,
        ),
        (
            KnowledgeBackendFailureKind::ResponseLimit,
            KnowledgeReasonCode::BackendResponseLimitExceeded,
        ),
        (
            KnowledgeBackendFailureKind::BackendUnavailable,
            KnowledgeReasonCode::BackendFailed,
        ),
    ] {
        let failure = KnowledgeBackendFailure {
            kind,
            http_status: Some(503),
            remote_code: Some("SECRET_SENTINEL".to_owned()),
            request_id: Some("unsafe?SECRET_SENTINEL".to_owned()),
        };
        assert_eq!(failure.reason_code(), reason);
        assert!(!format!("{failure} {failure:?}").contains("SECRET_SENTINEL"));
        let error: anyhow::Error = failure.into();
        assert!(error.downcast_ref::<KnowledgeBackendFailure>().is_some());
    }
}

#[test]
fn optional_wire_defaults_match_the_published_openapi_contract() -> anyhow::Result<()> {
    for field in [
        "service_name",
        "diagnostics",
        "index_generation",
        "embedding_profile_id",
    ] {
        let mut fixture = support::capabilities_fixture();
        fixture.as_object_mut().unwrap().remove(field);
        let capabilities: ZenKbCapabilities = serde_json::from_value(fixture)?;
        capabilities.validate()?;
        assert_eq!(capabilities.service_name, "ZenKB");
    }
    let mut fixture = support::resolve_fixture();
    fixture["citation"]
        .as_object_mut()
        .unwrap()
        .remove("schema_version");
    fixture
        .as_object_mut()
        .unwrap()
        .remove("current_revision_id");
    let resolved: ZenKbResolveResponse = serde_json::from_value(fixture)?;
    resolved.validate()?;
    assert_eq!(resolved.citation.schema_version, 1);
    Ok(())
}
#[test]
fn contract_three_rrf_and_model_identity_are_validated() -> anyhow::Result<()> {
    assert!(validate_zenkb_contract_version("3.0").is_ok());
    assert!(validate_zenkb_contract_version("4.0").is_err());
    let mut wire = support::search_fixture();
    wire["ranking_method"] = json!("rrf");
    wire["reranker"] = json!(null);
    wire["hits"][0]["ranking_method"] = json!("rrf");
    wire["hits"][0]["rerank_score"] = json!(null);
    wire["hits"][0]["reranker"] = json!(null);
    serde_json::from_value::<ZenKbSearchResponse>(wire.clone())?.validate()?;
    let mut invalid = wire.clone();
    invalid["hits"][0]["rerank_score"] = json!(0.5);
    assert!(serde_json::from_value::<ZenKbSearchResponse>(invalid)?
        .validate()
        .is_err());
    let identity = json!({"source":"catalog","model_name":"test-model","protocol":"cohere_rerank","adapter_version":"1","score_kind":"cohere_relevance_score","model_id":support::DOCUMENT,"model_revision_id":support::REVISION,"model_revision":1,"mutable_remote":true});
    wire["ranking_method"] = json!("model_rerank");
    wire["reranker"] = identity.clone();
    wire["hits"][0]["ranking_method"] = json!("model_rerank");
    wire["hits"][0]["reranker"] = identity;
    wire["hits"][0]["rerank_score"] = json!(0.7);
    serde_json::from_value::<ZenKbSearchResponse>(wire.clone())?.validate()?;
    wire["hits"][0]["reranker"]["model_revision"] = json!(2);
    assert!(serde_json::from_value::<ZenKbSearchResponse>(wire)?
        .validate()
        .is_err());
    let mut vision = support::search_fixture();
    vision["ranking_method"] = json!("rrf");
    vision["reranker"] = json!(null);
    vision["hits"][0]["ranking_method"] = json!("rrf");
    vision["hits"][0]["rerank_score"] = json!(null);
    vision["hits"][0]["reranker"] = json!(null);
    vision["hits"][0]["locator"]["generated_description"] = json!(true);
    assert!(serde_json::from_value::<ZenKbSearchResponse>(vision.clone())?
        .validate()
        .is_err());
    vision["hits"][0]["citation"]["locator"]["generated_description"] = json!(true);
    serde_json::from_value::<ZenKbSearchResponse>(vision)?.validate()?;
    Ok(())
}


#[test]
fn contract_3_1_accepts_openai_rerank_and_optional_search_timings() -> anyhow::Result<()> {
    validate_zenkb_contract_version("3.1")?;
    let mut wire = support::search_fixture();
    let identity = json!({
        "source": "catalog",
        "model_name": "test-openai-reranker",
        "protocol": "openai_rerank",
        "adapter_version": "openai-rerank-v1-1",
        "score_kind": "openai_relevance_score",
        "model_id": support::DOCUMENT,
        "model_revision_id": support::REVISION,
        "model_revision": 1,
        "mutable_remote": true
    });
    wire["stage_timings_ms"] = json!({
        "encode_ms": 1.0, "recall_ms": 2.0, "passage_read_ms": 0.5,
        "rerank_ms": 3.0, "finalize_ms": 1.0
    });
    wire["ranking_method"] = json!("model_rerank");
    wire["reranker"] = identity.clone();
    wire["hits"][0]["ranking_method"] = json!("model_rerank");
    wire["hits"][0]["reranker"] = identity;
    wire["hits"][0]["rerank_score"] = json!(0.7);
    serde_json::from_value::<ZenKbSearchResponse>(wire.clone())?.validate()?;

    wire["reranker"]["score_kind"] = json!("cohere_relevance_score");
    wire["hits"][0]["reranker"]["score_kind"] = json!("cohere_relevance_score");
    assert!(serde_json::from_value::<ZenKbSearchResponse>(wire)?
        .validate()
        .is_err());
    Ok(())
}
