use serde_json::json;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    FrontierFactSection, FrontierFactSourceKind, RuntimeEventId, RuntimeEventKind,
    RuntimeEventRecord, SessionId, SourceSequenceRange,
};

fn event(
    sequence_no: i64,
    event_kind: RuntimeEventKind,
    payload: serde_json::Value,
) -> RuntimeEventRecord {
    RuntimeEventRecord {
        event_id: RuntimeEventId(Uuid::new_v4()),
        session_id: SessionId(Uuid::new_v4()),
        sequence_no,
        event_kind,
        payload_json: serde_json::to_string(&payload).unwrap(),
        recorded_at: OffsetDateTime::UNIX_EPOCH,
    }
}

#[test]
fn allowlisted_runtime_events_project_to_range_bound_typed_facts() {
    let events = vec![
        event(
            1,
            RuntimeEventKind::TaskStateChanged,
            json!({"task_id":"secret-task","from_state":"running","to_state":"completed","reason":"provider_response poison"}),
        ),
        event(
            2,
            RuntimeEventKind::ModelCallCompleted,
            json!({"task_id":"secret-task","outcome":"completed","output_text_len":42}),
        ),
        event(
            3,
            RuntimeEventKind::KnowledgeRetrievalCompleted,
            json!({
                "selected_backend_ids":["secret-backend"],"state":"ready","reason_codes":["knowledge.search.ready"],
                "ready_backend_count":1,"zero_match_backend_count":0,"degraded_backend_count":0,
                "blocked_backend_count":0,"timeout_backend_count":0,"candidate_count":2,
                "selected_hit_count":1,"citation_count":1,"latency_bucket":"secret-latency",
                "token_budget":400,"truncated":false
            }),
        ),
        event(
            4,
            RuntimeEventKind::AssistantTurnFailed,
            json!({"task_id":"secret","turn_id":"secret","category":"provider_unavailable","exhausted":true,"recovery_path":"retry_later","provider":"secret-provider","model":"secret-model","display_message":"api_key=poison"}),
        ),
        event(
            5,
            RuntimeEventKind::ApprovalResolved,
            json!({"approval_request_id":"secret","task_id":"secret","approval_state":"resolved","decision":"approved","note":"BEGIN PRIVATE KEY poison"}),
        ),
        event(
            6,
            RuntimeEventKind::ContextFinalGuardEvaluated,
            json!({"task_id":"secret","model_call_id":"secret","attempt_id":"secret","provider":"secret-provider","model":"secret-model","state":"safe","reason":"within_hard_limit","estimated_input_units":100,"hard_input_limit_units":200,"remaining_reducible_stage_count":0,"degraded_stage_count":0,"provider_call_allowed":true}),
        ),
    ];
    let facts = zen_agent_app::project_semantic_fact_seeds_for_test(
        &events,
        SourceSequenceRange::new(1, 6).unwrap(),
    )
    .unwrap();
    assert_eq!(facts.len(), 6);
    assert_eq!(facts[0].section, FrontierFactSection::CompletedWork);
    assert_eq!(facts[1].section, FrontierFactSection::MaterialToolOutcomes);
    assert_eq!(facts[2].section, FrontierFactSection::MaterialToolOutcomes);
    assert_eq!(facts[3].section, FrontierFactSection::ErrorsAndRisks);
    assert_eq!(facts[4].section, FrontierFactSection::Decisions);
    assert_eq!(facts[5].section, FrontierFactSection::Constraints);
    for (index, fact) in facts.iter().enumerate() {
        let sequence = index as i64 + 1;
        assert_eq!(
            fact.source_range,
            SourceSequenceRange::new(sequence, sequence).unwrap()
        );
        assert_eq!(
            fact.source_kind,
            FrontierFactSourceKind::RuntimeEventProjection
        );
        assert!(fact.stable_key.starts_with("shareable."));
        for poison in [
            "secret-task",
            "secret-provider",
            "secret-model",
            "api_key",
            "BEGIN PRIVATE KEY",
            "provider_response",
        ] {
            assert!(!fact.value.contains(poison));
        }
    }
}

#[test]
fn raw_and_out_of_range_events_never_project_content() {
    let events = vec![
        event(
            1,
            RuntimeEventKind::UserPromptSubmitted,
            json!({"turn_id":"turn","prompt_text":"api_key=raw-user"}),
        ),
        event(
            2,
            RuntimeEventKind::AssistantDelta,
            json!({"task_id":"task","turn_id":"turn","delta_text":"raw-assistant","delta_index":0,"is_final_delta":false}),
        ),
        event(
            3,
            RuntimeEventKind::ToolCallCompleted,
            json!({"task_id":"task","tool_call_id":"call","tool_name":"tool","output_json":"{\"password\":\"poison\"}","output_projection_json":"raw-projection"}),
        ),
        event(
            9,
            RuntimeEventKind::ModelCallCompleted,
            json!({"task_id":"task","outcome":"completed","output_text_len":999}),
        ),
    ];
    let facts = zen_agent_app::project_semantic_fact_seeds_for_test(
        &events,
        SourceSequenceRange::new(1, 3).unwrap(),
    )
    .unwrap();
    assert_eq!(facts.len(), 1);
    assert_eq!(facts[0].stable_key, "runtime_history");
    assert_eq!(facts[0].value, "durable events 1..3");
}

#[test]
fn malformed_or_unknown_typed_values_are_non_shareable() {
    let events = vec![
        event(
            1,
            RuntimeEventKind::TaskStateChanged,
            json!({"not":"the payload"}),
        ),
        event(
            2,
            RuntimeEventKind::ModelCallCompleted,
            json!({"task_id":"task","outcome":"future-state","output_text_len":1}),
        ),
    ];
    let facts = zen_agent_app::project_semantic_fact_seeds_for_test(
        &events,
        SourceSequenceRange::new(1, 2).unwrap(),
    )
    .unwrap();
    assert_eq!(facts.len(), 1);
    assert_eq!(facts[0].stable_key, "runtime_history");
}
