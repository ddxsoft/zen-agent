use zen_agent_domain::{HistoryRead, HistoryRole, HistorySearch};

#[test]
fn history_cursor_schema_documents_bound_pagination_arguments() {
    for name in ["native.history.search", "native.history.read"] {
        let schema = zen_agent_domain::history_input_schema(name)
            .unwrap()
            .raw_json_schema
            .unwrap();
        let description = schema["properties"]["cursor"]["description"]
            .as_str()
            .unwrap();
        assert!(description.contains("unchanged"), "{description}");
        let bound = if name.ends_with("search") {
            "limit"
        } else {
            "before"
        };
        assert!(description.contains(bound), "{description}");
    }
}

#[test]
fn history_search_defaults_and_literal_query_survive() {
    let query: HistorySearch =
        serde_json::from_str(r#"{"query":"中文 OR source_digest"}"#).unwrap();
    assert_eq!(query.limit, 5);
    assert_eq!(query.query, "中文 OR source_digest");
    assert!(query.role.is_none());
    let query: HistorySearch =
        serde_json::from_str(r#"{"query":"理由","role":"assistant","limit":20}"#).unwrap();
    assert_eq!(query.role, Some(HistoryRole::Assistant));
}

#[test]
fn history_search_rejects_invalid_bounds_and_forged_authority() {
    for value in [
        serde_json::json!({"query":""}),
        serde_json::json!({"query":"  \n"}),
        serde_json::json!({"query":"中".repeat(683)}),
        serde_json::json!({"query":"x", "limit":0}),
        serde_json::json!({"query":"x", "limit":21}),
        serde_json::json!({"query":"x", "role":"thinking"}),
        serde_json::json!({"query":"x", "workspace_id":"other"}),
        serde_json::json!({"query":"x", "turn_id":"forged"}),
        serde_json::json!({"query":"x", "authorization_root":"E:/"}),
        serde_json::json!({"query":"x", "cursor":"x".repeat(257)}),
        serde_json::json!({"query":"x", "after":"2026-10-30T00:00:00Z", "before":"2026-10-29T00:00:00Z"}),
    ] {
        assert!(
            serde_json::from_value::<HistorySearch>(value.clone()).is_err(),
            "{value}"
        );
    }
}

#[test]
fn history_read_only_accepts_bounded_opaque_references() {
    let read: HistoryRead = serde_json::from_str(r#"{"reference":"opaque-ref"}"#).unwrap();
    assert_eq!((read.before, read.after), (3, 3));
    for value in [
        serde_json::json!({"reference":""}),
        serde_json::json!({"reference":"x", "before":11}),
        serde_json::json!({"reference":"x", "after":11}),
        serde_json::json!({"reference":"x".repeat(257)}),
        serde_json::json!({"reference":"x", "event_id":"raw-event"}),
        serde_json::json!({"reference":"x", "cursor":"x".repeat(257)}),
    ] {
        assert!(
            serde_json::from_value::<HistoryRead>(value.clone()).is_err(),
            "{value}"
        );
    }
}
