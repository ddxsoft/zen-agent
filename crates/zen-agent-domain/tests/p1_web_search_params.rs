use serde_json::{json, Value};
use zen_agent_domain::{retrieval_input_schema, WebSearchInput};

fn normalize(value: Value) -> Option<WebSearchInput> {
    serde_json::from_value::<WebSearchInput>(value)
        .ok()?
        .normalized()
        .ok()
}

#[test]
fn omitted_options_preserve_legacy_normalized_bytes() {
    let input = normalize(json!({"query":"  Rust 中文  "})).unwrap();
    assert_eq!(
        serde_json::to_string(&input).unwrap(),
        r#"{"query":"Rust 中文","max_results":5,"search_depth":"basic","topic":"general","include_domains":[],"exclude_domains":[],"time_range":null,"start_date":null,"end_date":null,"max_output_bytes":65536}"#,
    );
}

#[test]
fn supports_tavily_country_and_chunk_bounds() {
    for depth in ["basic", "advanced"] {
        for chunks in 1..=3 {
            let input = normalize(json!({"query":"Rust", "country":"united kingdom", "chunks_per_source":chunks, "search_depth":depth})).unwrap();
            let value = serde_json::to_value(input).unwrap();
            assert_eq!(value["country"], "united kingdom");
            assert_eq!(value["chunks_per_source"], chunks);
        }
    }
    for invalid in [
        json!({"query":"Rust", "country":"china", "topic":"news"}),
        json!({"query":"Rust", "country":"narnia"}),
        json!({"query":"Rust", "chunks_per_source":0}),
        json!({"query":"Rust", "chunks_per_source":4}),
        json!({"query":"Rust", "chunks_per_source":1.5}),
        json!({"query":"Rust", "auto_parameters":true}),
    ] {
        assert!(normalize(invalid.clone()).is_none(), "accepted {invalid}");
    }
}

#[test]
fn tool_schema_advertises_search_options() {
    let schema = retrieval_input_schema("native.web.search").unwrap();
    let value = schema.raw_json_schema.unwrap();
    let fields = &value["properties"];
    assert_eq!(fields["country"]["type"], "string");
    assert_eq!(fields["chunks_per_source"]["minimum"], 1);
    assert_eq!(fields["chunks_per_source"]["maximum"], 3);
}
