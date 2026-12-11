#![cfg(feature = "web-test-fixture")]
#[path = "support/v0221_tavily.rs"]
mod support;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use support::*;
use zen_agent_domain::*;
use zen_agent_ports::WebRetrievalPort;

fn input(urls: &[&str]) -> WebExtractInput {
    serde_json::from_value(json!({"urls":urls})).unwrap()
}
fn req(input: WebExtractInput) -> WebExtractRequest {
    WebExtractRequest {
        input,
        deadline: deadline(),
    }
}
fn page(url: &str, content: &str) -> Value {
    json!({"url":url,"raw_content":content})
}
const A: &str = "https://example.com/a";
const B: &str = "https://example.com/b";

#[tokio::test]
async fn extracts_in_requested_order_and_captures_fixed_payload() {
    let f = TavilyFixture::start(vec![FixtureResponse::json(json!({"results":[page(B,"乙"),page(A,"甲")],"failed_results":[],"usage":{"credits":0},"request_id":"extract-id"}))]).unwrap();
    let result = adapter(&f).extract(req(input(&[A, B]))).await.unwrap();
    assert_eq!(
        result
            .pages
            .iter()
            .map(|p| p.url.as_str())
            .collect::<Vec<_>>(),
        [A, B]
    );
    assert_eq!(result.pages[0].content, "甲");
    assert_eq!(result.usage.provider_reported_credits, Some(0));
    let requests = f.requests();
    assert_eq!(requests[0].path, "/extract");
    let body = &requests[0].body;
    assert_eq!(body["urls"], json!([A, B]));
    assert_eq!(body["format"], "markdown");
    assert_eq!(body["extract_depth"], "basic");
    assert_eq!(body["include_images"], false);
    assert_eq!(body["include_usage"], true);
    assert!(body["timeout"].as_f64().unwrap() > 1.0 && body["timeout"].as_f64().unwrap() <= 5.0);
    assert_eq!(body.as_object().unwrap().len(), 6);
}
#[tokio::test]
async fn partial_and_all_failure_preserve_requested_identity_without_raw_errors() {
    for results in [json!([page(A, "正文")]), json!([])] {
        let failed = if results.as_array().unwrap().is_empty() {
            json!([{"url":A,"error":SECRET},{"url":B,"error":SECRET}])
        } else {
            json!([{"url":B,"error":SECRET}])
        };
        let f = TavilyFixture::start(vec![FixtureResponse::json(
            json!({"results":results,"failed_results":failed}),
        )])
        .unwrap();
        let r = adapter(&f).extract(req(input(&[A, B]))).await.unwrap();
        assert_eq!(r.pages.len() + r.failures.len(), 2);
        assert!(r
            .failures
            .iter()
            .all(|v| v.reason_code == "web.extract_failed"));
        assert!(!serde_json::to_string(&r).unwrap().contains(SECRET));
        assert_eq!(f.request_count(), 1);
    }
}
#[tokio::test]
async fn provider_url_variants_that_normalize_identically_keep_requested_identity() {
    // Host case and the default port normalize to the requested URL, so the page
    // keeps the identity the caller asked for (cache keys and research evidence are
    // all keyed by that normalized URL).
    let f = TavilyFixture::start(vec![FixtureResponse::json(json!({
        "results":[page("https://EXAMPLE.com:443/a","甲")],
        "failed_results":[],
    }))])
    .unwrap();
    let result = adapter(&f).extract(req(input(&[A]))).await.unwrap();
    assert_eq!(result.pages.len(), 1);
    assert_eq!(result.pages[0].url, A);
}

#[tokio::test]
async fn rejects_unrequested_duplicate_conflicting_and_broken_collections() {
    let bad = [
        json!({"results":[page("https://evil.org/","evil")],"failed_results":[]}),
        json!({"results":[page(A,"a"),page(A,"b")],"failed_results":[]}),
        json!({"results":[page(A,"a")],"failed_results":[{"url":A,"error":"bad"}]}),
        json!({"results":[{"raw_content":"no URL"}],"failed_results":[]}),
        json!({"results":[],"failed_results":null}),
        json!({"results":null,"failed_results":[]}),
    ];
    for body in bad {
        let f = TavilyFixture::start(vec![
            FixtureResponse::json(body),
            FixtureResponse::json(json!({})),
        ])
        .unwrap();
        assert_eq!(
            code(&adapter(&f).extract(req(input(&[A]))).await.unwrap_err()),
            "web.provider_response_invalid"
        );
        assert_eq!(f.request_count(), 1);
    }
}
#[tokio::test]
async fn missing_and_empty_content_are_failures_never_empty_successful_pages() {
    for value in [
        json!({}),
        json!({"raw_content":"  "}),
        json!({"raw_content":9}),
    ] {
        let mut p = value;
        p["url"] = json!(A);
        let f = TavilyFixture::start(vec![FixtureResponse::json(
            json!({"results":[p],"failed_results":[]}),
        )])
        .unwrap();
        let r = adapter(&f).extract(req(input(&[A, B]))).await.unwrap();
        assert!(r.pages.is_empty());
        assert_eq!(r.failures.len(), 2);
        assert!(r
            .failures
            .iter()
            .all(|v| v.reason_code == "web.provider_response_invalid"));
    }
}
#[tokio::test]
async fn bounds_utf8_source_and_batch_and_hashes_retained_content() {
    let urls: Vec<String> = (0..5).map(|i| format!("https://example.com/{i}")).collect();
    let content = "中".repeat(100000);
    let f=TavilyFixture::start(vec![FixtureResponse::json(json!({"results":urls.iter().rev().map(|u|page(u,&content)).collect::<Vec<_>>(),"failed_results":[]}))]).unwrap();
    let r = adapter(&f)
        .extract(req(input(
            &urls.iter().map(String::as_str).collect::<Vec<_>>(),
        )))
        .await
        .unwrap();
    assert_eq!(r.pages.len(), 5);
    assert!(r.pages.iter().map(|p| p.content.len()).sum::<usize>() <= 1048576);
    for p in &r.pages {
        assert!(p.content.len() <= 262144 && !p.content.is_empty() && p.source_truncated);
        assert_eq!(p.citation.kind, WebCitationKind::ExtractedPage);
        assert_eq!(
            p.citation
                .reference
                .content_digest
                .as_ref()
                .unwrap()
                .as_str(),
            format!("sha256:{:x}", Sha256::digest(p.content.as_bytes()))
        );
        assert!(p.citation.title.as_str().len() <= 512);
    }
}
#[tokio::test]
async fn canonical_input_duplicates_and_private_targets_never_dispatch() {
    for urls in [vec!["https://EXAMPLE.com/a", A], vec!["http://127.1/"]] {
        let f = TavilyFixture::start(vec![]).unwrap();
        assert_eq!(
            code(&adapter(&f).extract(req(input(&urls))).await.unwrap_err()),
            "retrieval.invalid_argument"
        );
        assert_eq!(f.request_count(), 0);
    }
}
#[tokio::test]
async fn basic_advanced_timeouts_and_text_format_are_explicit() {
    for (depth, seconds) in [(ExtractDepth::Basic, 10.0), (ExtractDepth::Advanced, 20.0)] {
        let f = TavilyFixture::start(vec![FixtureResponse::json(
            json!({"results":[page(A,"text")],"failed_results":[]}),
        )])
        .unwrap();
        let profile = zen_agent_core::WebRetrievalProfileConfig {
            enabled: true,
            credential_ref: "tavily-main".into(),
            allow_advanced: true,
            ..Default::default()
        };
        let adapter = zen_agent_adapters::TavilyWebRetrieval::new_for_fixture(
            zen_agent_adapters::ValidatedWebConfig::try_from(&profile).unwrap(),
            FixturePool::ready(),
            &f.endpoint(),
        )
        .unwrap();
        let mut request = req(input(&[A]));
        request.input.extract_depth = depth;
        request.input.format = ExtractFormat::Text;
        request.deadline = time::OffsetDateTime::now_utc() + time::Duration::seconds(30);
        assert_eq!(
            adapter.extract(request).await.unwrap().pages[0].format,
            ExtractFormat::Text
        );
        assert_eq!(f.requests()[0].body["timeout"].as_f64(), Some(seconds));
        assert_eq!(f.requests()[0].body["format"], "text");
    }
}
#[tokio::test]
async fn insufficient_deadline_or_disallowed_advanced_sends_nothing() {
    let f = TavilyFixture::start(vec![]).unwrap();
    let mut r = req(input(&[A]));
    r.deadline = time::OffsetDateTime::now_utc() + time::Duration::milliseconds(800);
    assert_eq!(
        code(&adapter(&f).extract(r).await.unwrap_err()),
        "web.timeout"
    );
    let mut r = req(input(&[A]));
    r.input.extract_depth = ExtractDepth::Advanced;
    assert_eq!(
        code(&adapter(&f).extract(r).await.unwrap_err()),
        "retrieval.invalid_argument"
    );
    assert_eq!(f.request_count(), 0);
}
#[tokio::test]
async fn slow_extract_is_bounded_by_shared_deadline_without_retry() {
    let mut slow = FixtureResponse::json(json!({"results":[page(A,"body")],"failed_results":[]}));
    slow.delay_millis = 1400;
    let f = TavilyFixture::start(vec![slow, FixtureResponse::json(json!({}))]).unwrap();
    let mut r = req(input(&[A]));
    r.deadline = time::OffsetDateTime::now_utc() + time::Duration::milliseconds(1100);
    assert_eq!(
        code(&adapter(&f).extract(r).await.unwrap_err()),
        "web.timeout"
    );
    assert_eq!(f.request_count(), 1);
}
