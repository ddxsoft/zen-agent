#![cfg(feature = "web-test-fixture")]
#[path = "support/v0221_tavily.rs"]
mod support;

use serde_json::json;
use support::*;
use zen_agent_ports::WebRetrievalPort;

#[tokio::test]
async fn sends_explicit_options_for_both_search_depths() {
    let fixture = TavilyFixture::start(vec![
        FixtureResponse::json(json!({"results":[]})),
        FixtureResponse::json(json!({"results":[]})),
        FixtureResponse::json(json!({"results":[]})),
    ])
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
        &fixture.endpoint(),
    )
    .unwrap();
    adapter.search(request(input())).await.unwrap();
    for depth in ["basic", "advanced"] {
        let input = serde_json::from_value(json!({
            "query":"Rust 中文文档", "search_depth":depth,
            "country":"united kingdom", "chunks_per_source":2,
        }))
        .unwrap();
        adapter.search(request(input)).await.unwrap();
    }
    let requests = fixture.requests();
    assert!(requests[0].body.get("country").is_none());
    assert!(requests[0].body.get("chunks_per_source").is_none());
    for (request, depth) in requests[1..].iter().zip(["basic", "advanced"]) {
        assert_eq!(request.body["search_depth"], depth);
        assert_eq!(request.body["country"], "united kingdom");
        assert_eq!(request.body["chunks_per_source"], 2);
        assert_eq!(request.body["auto_parameters"], false);
    }
}
