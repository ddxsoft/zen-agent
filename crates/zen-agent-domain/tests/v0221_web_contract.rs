use serde_json::{json, Value};
use zen_agent_domain::*;

fn search(value: Value) -> bool {
    serde_json::from_value::<WebSearchInput>(value).is_ok_and(|input| input.validate().is_ok())
}
fn extract(value: Value) -> bool {
    serde_json::from_value::<WebExtractInput>(value).is_ok_and(|input| input.validate().is_ok())
}

#[test]
fn search_defaults_and_valid_dates() {
    let input: WebSearchInput = serde_json::from_value(json!({"query":"Rust 中文文档"})).unwrap();
    assert_eq!((input.max_results, input.max_output_bytes), (5, 65536));
    assert_eq!(
        (input.search_depth, input.topic),
        (SearchDepth::Basic, SearchTopic::General)
    );
    for date in ["2024-02-29", "2026-10-10"] {
        assert!(search(json!({"query":"中文", "start_date":date})));
    }
}
#[test]
fn search_rejects_invalid_arguments() {
    for value in [
        json!({"query":" "}),
        json!({"query":"Rust","max_results":0}),
        json!({"query":"Rust","max_results":11}),
        json!({"query":"Rust","max_results":1.5}),
        json!({"query":"Rust","search_depth":"deep"}),
        json!({"query":"Rust","topic":"finance"}),
        json!({"query":"Rust","time_range":"week","start_date":"2026-10-01"}),
        json!({"query":"Rust","start_date":"2026-02-30"}),
        json!({"query":"Rust","start_date":"2026-10-11","end_date":"2026-10-10"}),
        json!({"query":"Rust","start_date":"二〇二六-10-10"}),
        json!({"query":"Rust","start_date":"2026-2-01"}),
        json!({"query":"Rust","credential_ref":"other-user"}),
    ] {
        assert!(!search(value.clone()), "accepted {value}");
    }
}
#[test]
fn utf8_and_output_boundaries() {
    for (size, valid) in [(4096, true), (4097, false)] {
        assert_eq!(search(json!({"query":"a".repeat(size)})), valid);
        assert_eq!(
            search(json!({"query":format!("{}{}","中".repeat(1365),"a".repeat(size-4095))})),
            valid
        );
    }
    for (size, valid) in [(4095, false), (4096, true), (65536, true), (65537, false)] {
        assert_eq!(
            search(json!({"query":"Rust","max_output_bytes":size})),
            valid
        );
    }
}
#[test]
fn domains_reject_duplicates_overlap_and_non_domains() {
    for value in [
        json!({"query":"Rust","include_domains":["docs.rs","DOCS.RS."]}),
        json!({"query":"Rust","include_domains":["docs.rs"],"exclude_domains":["docs.rs"]}),
        json!({"query":"Rust","include_domains":["docs.rs"],"exclude_domains":["a.docs.rs"]}),
        json!({"query":"Rust","include_domains":["https://docs.rs/"]}),
        json!({"query":"Rust","include_domains":["127.0.0.1"]}),
        json!({"query":"Rust","include_domains":["*.docs.rs"]}),
        json!({"query":"Rust","include_domains":["docs.rs:443"]}),
        json!({"query":"Rust","include_domains":(0..21).map(|i|format!("a{i}.rs")).collect::<Vec<_>>()}),
    ] {
        assert!(!search(value.clone()), "accepted {value}");
    }
    assert!(search(
        json!({"query":"Rust","include_domains":["DOCS.RS."],"exclude_domains":["other.rs"]})
    ));
}
#[test]
fn extract_count_bytes_and_duplicates() {
    assert!(extract(json!({"urls":["https://docs.rs/"]})));
    for value in [
        json!({"urls":[]}),
        json!({"urls":(0..11).map(|i| format!("https://docs.rs/{i}")).collect::<Vec<_>>()}),
        json!({"urls":["x","x"]}),
        json!({"urls":["x".repeat(2049)]}),
        json!({"urls":[""]}),
        json!({"urls":["x"],"endpoint":"evil"}),
    ] {
        assert!(!extract(value.clone()), "accepted {value}");
    }
    assert!(extract(json!({"urls":["x".repeat(2048)]})));
}
#[test]
fn schema_has_all_fields_and_bounds() {
    for (name, required, count) in [
        ("native.web.search", "", 13),
        ("native.web.fetch", "", 6),
        ("knowledge.search", "query", 6),
        ("knowledge.fetch", "reference_id", 3),
    ] {
        let schema = retrieval_input_schema(name)
            .unwrap()
            .raw_json_schema
            .unwrap();
        assert_eq!(schema["additionalProperties"], false);
        assert_eq!(schema["properties"].as_object().unwrap().len(), count);
        if !required.is_empty() {
            assert_eq!(schema["required"], json!([required]));
        }
        assert_eq!(schema["properties"]["max_output_bytes"]["minimum"], 4096);
        assert_eq!(schema["properties"]["max_output_bytes"]["maximum"], 65536);
    }
}
#[test]
fn web_citation_digest_accepts_only_exact_lowercase_sha256_without_changing_legacy_ids() {
    use zen_agent_domain::KnowledgeContentDigest;
    let hex = "a".repeat(64);
    let digest = KnowledgeContentDigest::from_sha256_hex(&hex).expect("valid web digest");
    assert_eq!(digest.as_str(), format!("sha256:{hex}"));
    assert!(KnowledgeContentDigest::new("legacy.digest-id").is_ok());
    for invalid in [
        "a".repeat(63),
        "a".repeat(65),
        "A".repeat(64),
        "z".repeat(64),
        "../".repeat(22),
    ] {
        assert!(KnowledgeContentDigest::from_sha256_hex(&invalid).is_err());
    }
    assert_eq!(
        serde_json::to_value(digest).unwrap(),
        serde_json::json!(format!("sha256:{hex}"))
    );
}

#[test]
fn disabled_advanced_is_not_offered_in_model_visible_web_schemas() {
    for (name, field) in [
        ("native.web.search", "search_depth"),
        ("native.web.fetch", "extract_depth"),
    ] {
        let mut tool = zen_agent_domain::ToolSpec::native(
            name,
            "web",
            zen_agent_domain::retrieval_input_schema(name).unwrap(),
        );
        zen_agent_domain::apply_web_depth_policy(&mut tool, false);
        let schema = tool.input_schema.raw_json_schema.as_ref().unwrap();
        assert_eq!(
            schema["properties"][field]["enum"],
            serde_json::json!(["basic"])
        );
        assert_eq!(schema["properties"][field]["default"], "basic");
        zen_agent_domain::apply_web_depth_policy(&mut tool, true);
        assert_eq!(
            tool.input_schema.raw_json_schema.as_ref().unwrap()["properties"][field]["enum"],
            serde_json::json!(["basic", "advanced"])
        );
    }
}
