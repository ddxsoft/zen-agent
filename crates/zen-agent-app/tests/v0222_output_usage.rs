#[path = "support/mobile_outputs.rs"]
mod fixture;
use serde_json::{json, Value};
use zen_agent_app::document_delivery::usage::reduce_output_usage;
use zen_agent_domain::{
    document_delivery::{OutputGenerationUsage, OutputUsageAttempt, UsageState},
    RuntimeEventId, RuntimeEventKind as Kind, RuntimeEventRecord, SessionId,
};

const SESSION: &str = "11111111-1111-4111-8111-111111111111";
fn event(kind: Kind, body: Value) -> RuntimeEventRecord {
    RuntimeEventRecord {
        event_id: RuntimeEventId(uuid::Uuid::new_v4()),
        session_id: SessionId(uuid::Uuid::parse_str(SESSION).unwrap()),
        sequence_no: 1,
        event_kind: kind,
        payload_json: body.to_string(),
        recorded_at: time::OffsetDateTime::now_utc(),
    }
}
fn start(turn: &str, n: u32, provider: &str) -> RuntimeEventRecord {
    event(
        Kind::ModelCallStarted,
        json!({"task_id":"task","provider":provider,"model":"model","model_call_id":format!("{turn}:model-call:1"),"attempt_id":format!("{turn}:model-call:1:attempt:{n}:generation:0"),"attempt_no":n,"provider_generation":0}),
    )
}
fn usage(turn: &str, n: u32, provider: &str, input: u32, output: u32) -> RuntimeEventRecord {
    event(
        Kind::ProviderUsageRecorded,
        json!({"task_id":"task","provider":provider,"model":"model","invocation_id":format!("{turn}:model-call:1:attempt:{n}:generation:0"),"input_tokens":input,"output_tokens":output,"total_tokens":input+output}),
    )
}

#[test]
fn turns_tasks_sessions_and_fallback_attempts_are_attributed_exactly_once() {
    let mut wrong_task = usage("a", 1, "primary", 900, 900);
    wrong_task.payload_json = wrong_task.payload_json.replace("task", "other");
    let mut wrong_session = usage("a", 1, "primary", 900, 900);
    wrong_session.session_id = SessionId(uuid::Uuid::new_v4());
    let records = vec![
        start("a", 1, "primary"),
        usage("a", 1, "primary", 10, 3),
        start("b", 1, "primary"),
        usage("b", 1, "primary", 900, 900),
        start("a", 2, "fallback"),
        usage("a", 2, "fallback", 20, 5),
        usage("a", 1, "primary", 10, 3),
        wrong_task,
        wrong_session,
    ];
    let observed = reduce_output_usage(&records, SESSION, "a", "task").unwrap();
    assert_eq!(observed.attempts.len(), 2);
    assert_eq!(observed.attempts[1].provider, "fallback");
    assert_eq!(observed.input_tokens, Some(30));
    assert_eq!(observed.output_tokens, Some(8));
    assert_eq!(observed.total_tokens, Some(38));
    assert_eq!(observed.state, UsageState::Complete);
}

#[test]
fn missing_and_legacy_usage_stay_unknown_or_partial() {
    let records = vec![start("a", 1, "primary"), start("a", 2, "fallback")];
    let missing = reduce_output_usage(&records, SESSION, "a", "task").unwrap();
    assert_eq!(missing.state, UsageState::Unknown);
    assert_eq!(missing.attempts.len(), 2);
    assert_eq!(missing.total_tokens, None);
    let mut partial = records;
    partial.push(usage("a", 2, "fallback", 20, 5));
    let observed = reduce_output_usage(&partial, SESSION, "a", "task").unwrap();
    assert_eq!(observed.state, UsageState::Partial);
    assert_eq!(observed.input_tokens, None);
    assert_eq!(observed.attempts[0].input_tokens, None);
    let legacy = event(
        Kind::ProviderUsageRecorded,
        json!({"task_id":"task","provider":"primary","model":"model","input_tokens":800,"output_tokens":10}),
    );
    partial.push(legacy);
    assert_eq!(
        reduce_output_usage(&partial, SESSION, "a", "task")
            .unwrap()
            .total_tokens,
        None
    );
}

#[test]
fn partial_fields_conflicting_duplicates_and_legacy_starts_are_not_totals() {
    let mut no_total = usage("a", 1, "primary", 10, 3);
    let mut body: Value = serde_json::from_str(&no_total.payload_json).unwrap();
    body.as_object_mut().unwrap().remove("total_tokens");
    no_total.payload_json = body.to_string();
    let partial =
        reduce_output_usage(&[start("a", 1, "primary"), no_total], SESSION, "a", "task").unwrap();
    assert_eq!(partial.state, UsageState::Partial);
    assert_eq!(partial.input_tokens, Some(10));
    assert_eq!(partial.total_tokens, None);
    let mut records = vec![
        start("a", 1, "primary"),
        usage("a", 1, "primary", 10, 3),
        usage("a", 1, "primary", 12, 3),
    ];
    let conflict = reduce_output_usage(&records, SESSION, "a", "task").unwrap();
    assert_eq!(conflict.total_tokens, None);
    assert_ne!(conflict.state, UsageState::Complete);
    records.pop();
    records.push(event(
        Kind::ModelCallStarted,
        json!({"task_id":"task","provider":"primary","model":"model"}),
    ));
    assert_eq!(
        reduce_output_usage(&records, SESSION, "a", "task")
            .unwrap()
            .total_tokens,
        None
    );
}

#[test]
fn token_aggregation_overflow_is_an_explicit_failure() {
    let attempt = |id: &str, n| OutputUsageAttempt {
        attempt_id: id.into(),
        provider: "p".into(),
        model: "m".into(),
        input_tokens: Some(n),
        output_tokens: Some(1),
        total_tokens: Some(n),
    };
    assert_eq!(
        OutputGenerationUsage::from_attempts(vec![attempt("a", u64::MAX), attempt("b", 1)], false)
            .unwrap_err()
            .code,
        "usage_overflow"
    );
}

#[test]
fn zero_is_observed_but_an_unbound_legacy_event_cannot_be_guessed() {
    let mut events = vec![start("a", 1, "primary"), usage("a", 1, "primary", 0, 0)];
    let zero = reduce_output_usage(&events, SESSION, "a", "task").unwrap();
    assert_eq!(zero.state, UsageState::Complete);
    assert_eq!(zero.total_tokens, Some(0));
    events.push(event(Kind::ProviderUsageRecorded, json!({"task_id":"task","provider":"primary","model":"model","input_tokens":800,"output_tokens":10,"total_tokens":810})));
    let uncertain = reduce_output_usage(&events, SESSION, "a", "task").unwrap();
    assert_eq!(uncertain.attempts.len(), 1);
    assert_eq!(uncertain.attempts[0].total_tokens, Some(0));
    assert_eq!(uncertain.state, UsageState::Partial);
    assert_eq!(uncertain.total_tokens, None);
    let orphan =
        reduce_output_usage(&[usage("a", 1, "primary", 10, 3)], SESSION, "a", "task").unwrap();
    assert_eq!(orphan.state, UsageState::Unknown);
    assert!(orphan.attempts.is_empty());
}

#[tokio::test]
async fn actual_provider_usage_reaches_output_without_another_model_request() {
    let f = fixture::fixture("usage", false).await.unwrap();
    for n in 1..=2 {
        let mut command = f.command.clone();
        command.client_output_id = uuid::Uuid::new_v4().to_string();
        let accepted = f
            .outputs
            .accept_output(&f.principal, &f.session_id, command.clone())
            .await
            .unwrap();
        let record = fixture::terminal(&f, &accepted.output_id).await;
        let usage: OutputGenerationUsage = serde_json::from_value(
            record
                .generation_result
                .as_ref()
                .unwrap()
                .usage
                .clone()
                .expect("provider usage persisted"),
        )
        .unwrap();
        assert_eq!(usage.state, UsageState::Complete);
        assert_eq!(usage.input_tokens, Some(10 * n));
        assert_eq!(usage.attempts.len(), 1);
        assert!(record
            .generation_result
            .as_ref()
            .unwrap()
            .model
            .as_ref()
            .unwrap()["model_call_id"]
            .as_str()
            .unwrap()
            .starts_with(&format!("{}:model-call:", record.turn_id)));
        assert_eq!(
            record.document.as_ref().unwrap()["provenance"]["usage"],
            serde_json::to_value(usage).unwrap()
        );
        f.outputs
            .accept_output(&f.principal, &f.session_id, command)
            .await
            .unwrap();
        f.outputs
            .get_output(&f.principal, &accepted.output_id)
            .await
            .unwrap();
        assert_eq!(f.calls.lock().unwrap().len(), n as usize);
    }
}
