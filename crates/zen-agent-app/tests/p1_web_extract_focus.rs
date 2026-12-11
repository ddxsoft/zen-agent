#[path = "support/v0221_runtime.rs"]
mod web_fixture;

use anyhow::Result;
use serde_json::{json, Value};
use web_fixture::{http::FixtureResponse, RuntimeFixture};
use zen_agent_domain::WebExtractInput;

async fn fetch(fixture: &RuntimeFixture, input: &Value) -> Result<Value> {
    let waiting = fixture
        .app
        .session()
        .submit_prompt(
            fixture.session.clone(),
            format!("tool:native.web.fetch {input}"),
        )
        .await?;
    assert_eq!(waiting.task_lifecycle_state, "WAITING_APPROVAL");
    let approved = fixture
        .app
        .task()
        .respond_approval(
            waiting.approval_request_id.unwrap(),
            "approve".into(),
            "test extract".into(),
        )
        .await?;
    let calls = fixture
        .app
        .task()
        .list_task_tool_calls(approved.task_id)
        .await?;
    Ok(serde_json::from_str(
        calls[0].output_json.as_ref().unwrap(),
    )?)
}

#[test]
fn focus_rejects_out_of_bounds_queries_and_chunk_counts() {
    let urls = json!(["https://example.com/a"]);
    let is_valid = |focus| {
        serde_json::from_value::<WebExtractInput>(json!({"urls":urls,"focus":focus}))
            .is_ok_and(|input| input.validate().is_ok())
    };
    assert!(is_valid(json!({"query":"中".repeat(170)})));
    for invalid in [
        json!({"query":"  "}),
        json!({"query":"中".repeat(171)}),
        json!({"query":"focus","chunks_per_source":0}),
        json!({"query":"focus","chunks_per_source":6}),
        json!({"query":"focus","chunks_per_source":null}),
    ] {
        assert!(!is_valid(invalid));
    }
}

#[test]
fn absent_focus_keeps_original_normalized_input_bytes() {
    let input: WebExtractInput =
        serde_json::from_str(r#"{"urls":["https://example.com/a"]}"#).unwrap();
    assert_eq!(
        serde_json::to_string(&input.normalized().unwrap()).unwrap(),
        r#"{"urls":["https://example.com/a"],"extract_depth":"basic","format":"markdown"}"#
    );
}

#[tokio::test]
async fn focused_pagination_preserves_scope_and_charges_only_initial_extract() -> Result<()> {
    let url = "https://example.com/long-page";
    let fixture = RuntimeFixture::start(vec![FixtureResponse::json(json!({
        "results":[{"url":url,"raw_content":"Relevant paragraph. ".repeat(400)}],
        "failed_results":[]
    }))])
    .await?;
    let initial = fetch(
        &fixture,
        &json!({"urls":[url],"focus":{"query":"topic"},"max_output_bytes":4096}),
    )
    .await?;
    assert_eq!(initial["content_scope"], "focused_excerpts");
    assert_eq!(initial["pages"][0]["citation"]["kind"], "extracted_excerpt");
    assert_eq!(initial["usage"]["budget_charged_credits"], 1);
    let cursor = initial["next_cursor"]
        .as_str()
        .expect("focused page has a cursor");
    let continued = fetch(&fixture, &json!({"cursor":cursor,"max_output_bytes":4096})).await?;
    assert_eq!(continued["snapshot_id"], initial["snapshot_id"]);
    assert_eq!(continued["content_scope"], "focused_excerpts");
    assert_eq!(
        continued["pages"][0]["citation"]["kind"],
        "extracted_excerpt"
    );
    assert_eq!(continued["usage"]["budget_charged_credits"], 0);
    assert_eq!(fixture.http.request_count(), 1);
    Ok(())
}

#[tokio::test]
async fn extraction_reserves_credits_by_groups_of_five() -> Result<()> {
    for (count, expected) in [(1, 1), (5, 1), (6, 2), (10, 2)] {
        let urls: Vec<_> = (0..count)
            .map(|i| format!("https://example.com/src/{i}"))
            .collect();
        let results: Vec<_> = urls
            .iter()
            .map(|url| json!({"url":url,"raw_content":"Page"}))
            .collect();
        let fixture = RuntimeFixture::start(vec![FixtureResponse::json(json!({
            "results":results,"failed_results":[],"usage":{"credits":expected},
        }))])
        .await?;
        let response = fetch(&fixture, &json!({"urls":urls})).await?;
        assert!(response.get("content_scope").is_none());
        assert_eq!(response["pages"][0]["citation"]["kind"], "extracted_page");
        assert_eq!(response["usage"]["budget_charged_credits"], expected);
        assert_eq!(fixture.http.request_count(), 1);
    }
    Ok(())
}
