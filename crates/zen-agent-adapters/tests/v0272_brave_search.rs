#![cfg(feature = "web-test-fixture")]

use anyhow::Result;
use async_trait::async_trait;
use serde_json::json;
use std::sync::Arc;
use zen_agent_adapters::{BraveSearchFixture, BraveSearchLanguage};
use zen_agent_domain::{RetrievalError, WebSearchInput};
use zen_agent_ports::{
    CredentialLookupRequest, CredentialMetadataSnapshot, CredentialPoolPort,
    CredentialReadinessQuery, CredentialReadinessSnapshot, ResolvedCredentialSecret,
    WebRetrievalPort,
};

#[path = "support/v0221_tavily.rs"]
mod http;

struct BraveFixtureCredential;

#[async_trait]
impl CredentialPoolPort for BraveFixtureCredential {
    async fn resolve_secret(
        &self,
        request: CredentialLookupRequest,
    ) -> Result<ResolvedCredentialSecret> {
        assert_eq!(request.credential_ref.as_str(), "brave-fixture");
        Ok(ResolvedCredentialSecret::new("fixture-brave-secret".into()))
    }

    async fn get_metadata(
        &self,
        _: CredentialLookupRequest,
    ) -> Result<Option<CredentialMetadataSnapshot>> {
        unreachable!()
    }

    async fn list_metadata(
        &self,
        _: CredentialReadinessQuery,
    ) -> Result<Vec<CredentialMetadataSnapshot>> {
        unreachable!()
    }

    async fn readiness_snapshot(
        &self,
        _: CredentialReadinessQuery,
    ) -> Result<CredentialReadinessSnapshot> {
        unreachable!()
    }
}

fn adapter(endpoint: &str, cap: u64, language: BraveSearchLanguage) -> Result<BraveSearchFixture> {
    BraveSearchFixture::new(
        http::config(cap),
        Arc::new(BraveFixtureCredential),
        "brave-fixture",
        endpoint,
        language,
    )
}

#[tokio::test]
async fn chinese_search_preserves_the_selected_language_and_uses_independent_auth() -> Result<()> {
    let fixture = http::TavilyFixture::start(vec![http::FixtureResponse::json(json!({
        "type":"search",
        "web":{"results":[
            {"title":"原始文件","url":"https://example.com/source","description":"中文摘录"},
            {"title":"重复","url":"https://example.com/source","description":"重复"},
            {"title":"无效","url":"https://localhost/","description":"无效"}
        ]}
    }))])?;
    let port = adapter(
        &fixture.endpoint(),
        4096,
        BraveSearchLanguage::SimplifiedChinese,
    )?;
    let result = port.search(http::request(http::input())).await?;
    assert_eq!(result.items.len(), 1);
    assert_eq!(result.filtered_count, 2);
    assert_eq!(result.items[0].citation.provider, "brave");
    assert_eq!(result.usage.provider_reported_credits, None);
    let calls = fixture.requests();
    assert_eq!(calls[0].path, "/res/v1/web/search");
    assert_eq!(
        calls[0].headers["x-subscription-token"],
        "fixture-brave-secret"
    );
    assert!(!calls[0].headers.contains_key("authorization"));
    assert_eq!(calls[0].body["search_lang"], "zh-hans");
    assert_eq!(calls[0].body["country"], "ALL");
    assert_eq!(calls[0].body["text_decorations"], false);
    assert_eq!(calls[0].body["q"], "Rust 中文文档");
    Ok(())
}

#[tokio::test]
async fn incompatible_input_is_rejected_before_provider_request() -> Result<()> {
    let fixture = http::TavilyFixture::start(Vec::new())?;
    let port = adapter(&fixture.endpoint(), 4096, BraveSearchLanguage::English)?;
    for options in [
        json!({"query":"test","search_depth":"advanced"}),
        json!({"query":"test","topic":"news"}),
        json!({"query":"test","country":"china"}),
        json!({"query":"test","include_domains":["example.com"]}),
        json!({"query":"test","time_range":"month"}),
    ] {
        let input: WebSearchInput = serde_json::from_value(options)?;
        let failure = port.search(http::request(input)).await.unwrap_err();
        let error = failure.downcast_ref::<RetrievalError>().unwrap();
        assert_eq!(error.reason_code(), "web.provider_unsupported_input");
        assert!(!error.dispatched());
    }
    assert_eq!(fixture.request_count(), 0);
    assert!(adapter(
        "https://api.search.brave.com",
        4096,
        BraveSearchLanguage::English
    )
    .is_err());
    Ok(())
}

#[tokio::test]
async fn malformed_rate_limited_oversized_and_redirected_responses_are_bounded() -> Result<()> {
    let sink = http::TavilyFixture::start(Vec::new())?;
    let mut redirect = http::FixtureResponse::bytes(Vec::new());
    redirect.status = 307;
    redirect.location = Some(format!("{}/redirected", sink.endpoint()));
    let mut limited = http::FixtureResponse::bytes(b"fixture-brave-secret".to_vec());
    limited.status = 429;
    let fixture = http::TavilyFixture::start(vec![
        http::FixtureResponse::bytes(b"invalid JSON fixture-brave-secret".to_vec()),
        limited,
        http::FixtureResponse::bytes(vec![b'x'; 4097]),
        redirect,
    ])?;
    let port = adapter(
        &fixture.endpoint(),
        4096,
        BraveSearchLanguage::TraditionalChinese,
    )?;
    for reason in [
        "web.provider_response_invalid",
        "web.rate_limited",
        "web.response_limit_exceeded",
        "web.provider_request_rejected",
    ] {
        let error = port.search(http::request(http::input())).await.unwrap_err();
        let mapped = error.downcast_ref::<RetrievalError>().unwrap();
        assert_eq!(mapped.reason_code(), reason);
        assert!(mapped.dispatched());
        assert!(!format!("{error:?}").contains("fixture-brave-secret"));
    }
    assert_eq!(fixture.request_count(), 4);
    assert_eq!(sink.request_count(), 0);
    assert_eq!(fixture.requests()[0].body["search_lang"], "zh-hant");
    Ok(())
}
