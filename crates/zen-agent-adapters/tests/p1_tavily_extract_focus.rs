#![cfg(feature = "web-test-fixture")]
#[path = "support/v0221_tavily.rs"]
mod support;

use serde_json::json;
use support::*;
use zen_agent_domain::WebExtractRequest;
use zen_agent_ports::WebRetrievalPort;

#[tokio::test]
async fn focus_sends_provider_options_and_labels_even_short_content_as_excerpts() {
    let url = "https://example.com/focus";
    let response = || {
        FixtureResponse::json(json!({
            "results":[{"url":url,"raw_content":"Short document."}], "failed_results":[]
        }))
    };
    let fixture = TavilyFixture::start(vec![response(), response(), response()]).unwrap();
    let client = adapter(&fixture);
    for (focus, expected, kind) in [
        (None, None, "extracted_page"),
        (
            Some(json!({"query":"  retention  "})),
            Some(3),
            "extracted_excerpt",
        ),
        (
            Some(json!({"query":"retention","chunks_per_source":5})),
            Some(5),
            "extracted_excerpt",
        ),
    ] {
        let mut input = json!({"urls":[url]});
        if let Some(focus) = focus {
            input["focus"] = focus;
        }
        let result = client
            .extract(WebExtractRequest {
                input: serde_json::from_value(input).unwrap(),
                deadline: deadline(),
            })
            .await
            .unwrap();
        assert_eq!(
            serde_json::to_value(result.pages[0].citation.kind).unwrap(),
            kind
        );
        let requests = fixture.requests();
        let body = &requests.last().unwrap().body;
        assert_eq!(
            body.get("chunks_per_source").and_then(|v| v.as_u64()),
            expected
        );
        assert_eq!(
            body.get("query").and_then(|v| v.as_str()),
            expected.map(|_| "retention")
        );
    }
}

#[tokio::test]
async fn extraction_restores_requested_order_and_respects_one_mib_across_ten_urls() {
    let urls: Vec<_> = (0..10)
        .map(|i| format!("https://example.com/source/{i}"))
        .collect();
    let content = "x".repeat(262_144);
    let results: Vec<_> = urls[..5]
        .iter()
        .rev()
        .map(|url| {
            json!({
                "url":url,"raw_content":content
            })
        })
        .collect();
    let failed: Vec<_> = urls[5..]
        .iter()
        .rev()
        .map(|url| json!({"url":url}))
        .collect();
    let fixture = TavilyFixture::start(vec![FixtureResponse::json(json!({
        "results":results,"failed_results":failed
    }))])
    .unwrap();
    let result = adapter(&fixture)
        .extract(WebExtractRequest {
            input: serde_json::from_value(json!({"urls":urls,"focus":{"query":"retention"}}))
                .unwrap(),
            deadline: deadline(),
        })
        .await
        .unwrap();
    assert_eq!(fixture.request_count(), 1);
    assert_eq!(
        result
            .pages
            .iter()
            .map(|page| page.content.len())
            .sum::<usize>(),
        1_048_576
    );
    assert!(result
        .pages
        .iter()
        .map(|page| &page.url)
        .eq(urls[..4].iter()));
    assert!(result
        .failures
        .iter()
        .map(|failure| &failure.url)
        .eq(urls[4..].iter()));
    assert_eq!(result.failures[0].reason_code, "web.source_limit");
}
