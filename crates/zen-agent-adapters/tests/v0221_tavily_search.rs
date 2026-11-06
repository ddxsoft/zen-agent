#![cfg(feature = "web-test-fixture")]
#[path = "support/v0221_tavily.rs"]
mod support;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use support::*;
use zen_agent_domain::*;
use zen_agent_ports::WebRetrievalPort;

fn hit(url: &str) -> Value {
    json!({"title":"Rust 中文 \"引用\"", "url":url, "content":"中文摘要\\quote\"", "published_date":null, "score":0.99, "raw_content":"unused", "favicon":null})
}
#[tokio::test]
async fn sends_only_fixed_bounded_search_options_and_normalized_query() {
    let fixture = TavilyFixture::start(vec![FixtureResponse::json(json!({"results":[]}))]).unwrap();
    let mut input = input();
    input.query = "  Rust 中文文档  ".into();
    input.include_domains = vec!["Docs.RS.".into()];
    let result = adapter(&fixture).search(request(input)).await.unwrap();
    assert!(result.items.is_empty());
    assert_eq!(
        fixture.requests()[0].body,
        json!({"query":"Rust 中文文档","max_results":5,"search_depth":"basic","topic":"general","include_domains":["docs.rs"],"exclude_domains":[],"include_domains_mode":"restrict","auto_parameters":false,"include_answer":false,"include_raw_content":false,"include_images":false,"include_usage":true})
    );
}
#[tokio::test]
async fn filters_domains_canonical_duplicates_and_unsafe_urls_in_provider_order() {
    let fixture = TavilyFixture::start(vec![FixtureResponse::json(json!({"results":[hit("https://DOCS.rs:443/serde/"), hit("https://docs.rs/serde/"), hit("https://outside.example/x"), hit("https://docs.rs.evil.example/x"), hit("http://127.1/"), hit("https://blocked.docs.rs/x"), hit("https://sub.docs.rs/rust")]}))]).unwrap();
    let mut input = input();
    input.include_domains = vec!["docs.rs".into()];
    input.exclude_domains = vec!["outside.example".into()];
    let result = adapter(&fixture).search(request(input)).await.unwrap();
    assert_eq!(
        result
            .items
            .iter()
            .map(|i| (i.rank, i.url.as_str()))
            .collect::<Vec<_>>(),
        vec![
            (1, "https://docs.rs/serde/"),
            (6, "https://blocked.docs.rs/x"),
            (7, "https://sub.docs.rs/rust")
        ]
    );
    assert_eq!(result.filtered_count, 4);
    assert!(!result.truncated);
}
#[tokio::test]
async fn excluded_domain_boundary_does_not_filter_similar_suffix() {
    let fixture = TavilyFixture::start(vec![FixtureResponse::json(json!({"results":[hit("https://docs.rs/"), hit("https://sub.docs.rs/"), hit("https://notdocs.rs/")]}))]).unwrap();
    let mut input = input();
    input.exclude_domains = vec!["docs.rs".into()];
    let result = adapter(&fixture).search(request(input)).await.unwrap();
    assert_eq!(result.items.len(), 1);
    assert_eq!(result.items[0].url, "https://notdocs.rs/");
    assert_eq!(result.filtered_count, 2);
}
#[tokio::test]
async fn citation_uses_canonical_url_and_retained_excerpt_digest() {
    let fixture = TavilyFixture::start(vec![FixtureResponse::json(
        json!({"results":[hit("https://DOCS.rs:443/serde/")]}),
    )])
    .unwrap();
    let before = time::OffsetDateTime::now_utc();
    let result = adapter(&fixture).search(request(input())).await.unwrap();
    let after = time::OffsetDateTime::now_utc();
    let item = &result.items[0];
    let citation = &item.citation;
    let url_hash = format!("{:x}", Sha256::digest(item.url.as_bytes()));
    let content_hash = format!("{:x}", Sha256::digest(item.excerpt.as_bytes()));
    assert_eq!(citation.provider, "tavily");
    assert_eq!(citation.kind, WebCitationKind::SearchExcerpt);
    assert_eq!(citation.reference.backend_id.as_str(), "web.tavily");
    assert_eq!(
        citation.reference.source_id.as_str(),
        format!("web.{url_hash}")
    );
    assert_eq!(
        citation.reference.document_id.as_str(),
        format!("url.{url_hash}")
    );
    assert_eq!(
        citation.reference.chunk_id.as_ref().unwrap().as_str(),
        format!("excerpt.{content_hash}")
    );
    assert_eq!(
        citation.reference.content_digest.as_ref().unwrap().as_str(),
        format!("sha256:{content_hash}")
    );
    assert_eq!(citation.reference.uri.as_ref().unwrap().as_str(), item.url);
    assert_eq!(citation.title.as_str(), item.title);
    assert!(citation.fetched_at >= before && citation.fetched_at <= after);
    assert_eq!(item.published_at, None);
}
#[tokio::test]
async fn utf8_title_excerpt_and_request_id_bounds_mark_truncated() {
    let fixture = TavilyFixture::start(vec![FixtureResponse::json(json!({"results":[{"title":"中".repeat(200),"url":"https://docs.rs/","content":"中".repeat(3000)}],"request_id":"中".repeat(50)}))]).unwrap();
    let result = adapter(&fixture).search(request(input())).await.unwrap();
    assert!(result.truncated);
    assert_eq!(result.items[0].title.len(), 510);
    assert_eq!(result.items[0].excerpt.len(), 8190);
    assert_eq!(
        result.usage.provider_request_id.as_ref().unwrap().len(),
        126
    );
    let digest = format!(
        "sha256:{:x}",
        Sha256::digest(result.items[0].excerpt.as_bytes())
    );
    assert_eq!(
        result.items[0]
            .citation
            .reference
            .content_digest
            .as_ref()
            .unwrap()
            .as_str(),
        digest
    );
}
#[tokio::test]
async fn caps_result_count_without_turning_hits_into_empty_success() {
    let fixture = TavilyFixture::start(vec![FixtureResponse::json(json!({"results":[hit("https://docs.rs/1"),hit("https://docs.rs/2"),hit("https://docs.rs/3")]}))]).unwrap();
    let mut input = input();
    input.max_results = 2;
    let result = adapter(&fixture).search(request(input)).await.unwrap();
    assert_eq!(result.items.len(), 2);
    assert!(result.truncated);
}
#[tokio::test]
async fn required_response_fields_are_errors_and_legitimate_empty_results_are_allowed() {
    for body in [
        json!({}),
        json!({"results":null}),
        json!({"results":{}}),
        json!({"results":[null]}),
        json!({"results":[{"url":"https://docs.rs/","content":"text"}]}),
        json!({"results":[{"url":"https://docs.rs/","title":"title"}]}),
        json!({"results":[{"url":"https://docs.rs/","title":5,"content":"text"}]}),
        json!({"results":[{"url":"https://docs.rs/","title":" ","content":"text"}]}),
    ] {
        let fixture = TavilyFixture::start(vec![FixtureResponse::json(body)]).unwrap();
        assert_eq!(
            code(
                &adapter(&fixture)
                    .search(request(input()))
                    .await
                    .err()
                    .expect("malformed response accepted")
            ),
            "web.provider_response_invalid"
        );
    }
    let fixture = TavilyFixture::start(vec![FixtureResponse::json(json!({"results":[]}))]).unwrap();
    assert!(adapter(&fixture)
        .search(request(input()))
        .await
        .unwrap()
        .items
        .is_empty());
}
#[tokio::test]
async fn dates_enable_provider_filter_and_locally_exclude_proven_out_of_window_hits() {
    let mut early = hit("https://docs.rs/early");
    early["published_date"] = json!("Thu, 01 Oct 2026 17:00:00 GMT");
    let mut inside = hit("https://docs.rs/inside");
    inside["published_date"] = json!("2026-10-06T08:00:00Z");
    let mut late = hit("https://docs.rs/late");
    late["published_date"] = json!("2026-10-09");
    let fixture = TavilyFixture::start(vec![FixtureResponse::json(
        json!({"results":[early,inside,late,hit("https://docs.rs/unknown")]}),
    )])
    .unwrap();
    let mut input = input();
    input.start_date = Some("2026-10-05".into());
    input.end_date = Some("2026-10-08".into());
    let result = adapter(&fixture).search(request(input)).await.unwrap();
    assert_eq!(result.items.len(), 2);
    assert_eq!(result.filtered_count, 2);
    assert_eq!(
        result.items[0].published_at.as_deref(),
        Some("2026-10-06T08:00:00Z")
    );
    assert_eq!(result.items[1].published_at, None);
    let body = &fixture.requests()[0].body;
    assert_eq!(body["include_published_date"], true);
    assert_eq!(body["filter_by_published_date"], true);
    assert_eq!(body["start_date"], "2026-10-05");
    assert_eq!(body["end_date"], "2026-10-08");
    assert!(body.get("time_range").is_none());
}
#[tokio::test]
async fn time_range_and_advanced_news_options_follow_validated_config() {
    let fixture = TavilyFixture::start(vec![FixtureResponse::json(
        json!({"results":[hit("https://docs.rs/")]}),
    )])
    .unwrap();
    let profile = zen_agent_core::WebRetrievalProfileConfig {
        enabled: true,
        credential_ref: "tavily-main".into(),
        allow_advanced: true,
        ..Default::default()
    };
    let client = zen_agent_adapters::TavilyWebRetrieval::new_for_fixture(
        zen_agent_adapters::ValidatedWebConfig::try_from(&profile).unwrap(),
        FixturePool::ready(),
        &fixture.endpoint(),
    )
    .unwrap();
    let mut input = input();
    input.search_depth = SearchDepth::Advanced;
    input.topic = SearchTopic::News;
    input.time_range = Some(TimeRange::Week);
    assert_eq!(client.search(request(input)).await.unwrap().items.len(), 1);
    let body = &fixture.requests()[0].body;
    assert_eq!(body["search_depth"], "advanced");
    assert_eq!(body["topic"], "news");
    assert_eq!(body["time_range"], "week");
    assert_eq!(body["filter_by_published_date"], true);
    assert!(body.get("start_date").is_none());
}
#[tokio::test]
async fn invalid_input_and_disallowed_advanced_never_dispatch() {
    let fixture = TavilyFixture::start(vec![FixtureResponse::json(json!({"results":[]}))]).unwrap();
    let mut empty = input();
    empty.query = " ".into();
    let mut excessive = input();
    excessive.max_results = 11;
    for input in [empty, excessive] {
        assert!(adapter(&fixture).search(request(input)).await.is_err());
    }
    let mut input = input();
    input.search_depth = SearchDepth::Advanced;
    assert!(adapter(&fixture).search(request(input)).await.is_err());
    assert_eq!(fixture.request_count(), 0);
}
#[tokio::test]
async fn usage_accepts_missing_null_zero_and_integer_without_inventing_values() {
    for (body, expected) in [
        (json!({"results":[]}), None),
        (json!({"results":[],"usage":null,"request_id":null}), None),
        (json!({"results":[],"usage":{}}), None),
        (json!({"results":[],"usage":{"credits":0}}), Some(0)),
        (
            json!({"results":[],"usage":{"credits":2},"request_id":"request-2"}),
            Some(2),
        ),
    ] {
        let fixture = TavilyFixture::start(vec![
            FixtureResponse::json(body),
            FixtureResponse::json(json!({"results":[]})),
        ])
        .unwrap();
        let result = adapter(&fixture).search(request(input())).await.unwrap();
        assert_eq!(result.usage.provider_reported_credits, expected);
        assert_eq!(fixture.request_count(), 1);
    }
}
#[tokio::test]
async fn malformed_usage_is_failure_without_retries_or_raw_response_echo() {
    for usage in [
        json!({"credits":-1}),
        json!({"credits":1.5}),
        json!({"credits":2.0}),
        json!({"credits":4294967296u64}),
        json!({"credits":"2"}),
        json!({"credits":true}),
        json!([]),
        json!("bad"),
    ] {
        let fixture = TavilyFixture::start(vec![
            FixtureResponse::json(
                json!({"results":[],"usage":usage,"detail":format!("raw-body-error {SECRET}")}),
            ),
            FixtureResponse::json(json!({"results":[]})),
        ])
        .unwrap();
        let err = adapter(&fixture)
            .search(request(input()))
            .await
            .err()
            .expect("invalid usage accepted");
        assert_eq!(code(&err), "web.provider_response_invalid");
        assert!(err.downcast_ref::<RetrievalError>().unwrap().dispatched());
        assert!(!format!("{err:?}").contains(SECRET));
        assert_eq!(fixture.request_count(), 1);
    }
}
#[tokio::test]
async fn unrestricted_search_omits_domain_restriction_mode() {
    let fixture = TavilyFixture::start(vec![FixtureResponse::json(json!({"results":[]}))]).unwrap();
    let mut input = input();
    input.include_domains.clear();
    adapter(&fixture).search(request(input)).await.unwrap();
    assert!(fixture.requests()[0]
        .body
        .get("include_domains_mode")
        .is_none());
}
