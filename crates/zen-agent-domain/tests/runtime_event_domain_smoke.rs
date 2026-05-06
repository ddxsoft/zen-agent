use zen_agent_domain::{
    AssistantDeltaPayload, ContextSignalEmittedPayload, ModelCallCompletedPayload,
    ModelCallStartedPayload, RuntimeEventKind, SessionInterruptedPayload, SessionResumedPayload,
    TaskStateChangedPayload, ToolCallCompletedPayload, ToolCallRequestedPayload,
    ToolCallStartedPayload, ApprovalResolvedPayload, ProviderErrorClassifiedPayload,
};

fn assert_runtime_event_domain_smoke() {
    assert_eq!(
        RuntimeEventKind::SessionInterrupted.as_str(),
        "SessionInterrupted"
    );
    assert_eq!(RuntimeEventKind::SessionResumed.as_str(), "SessionResumed");
    assert_eq!(
        RuntimeEventKind::ModelCallStarted.as_str(),
        "ModelCallStarted"
    );
    assert_eq!(
        RuntimeEventKind::ModelCallCompleted.as_str(),
        "ModelCallCompleted"
    );
    assert_eq!(RuntimeEventKind::AssistantDelta.as_str(), "AssistantDelta");
    assert_eq!(
        RuntimeEventKind::TaskStateChanged.as_str(),
        "TaskStateChanged"
    );
    assert_eq!(
        RuntimeEventKind::ContextSignalEmitted.as_str(),
        "ContextSignalEmitted"
    );

    let interrupted = SessionInterruptedPayload {
        reason: "operator request".to_owned(),
    };
    let resumed = SessionResumedPayload {
        resumed_from: "INTERRUPTED".to_owned(),
    };
    let delta = AssistantDeltaPayload {
        task_id: "task-1".to_owned(),
        delta_text: "hello".to_owned(),
        delta_index: 0,
        is_final_delta: false,
    };
    let model_started = ModelCallStartedPayload {
        task_id: "task-1".to_owned(),
        provider: "stub".to_owned(),
        model: "stub".to_owned(),
    };
    let model_completed = ModelCallCompletedPayload {
        task_id: "task-1".to_owned(),
        outcome: "SUCCEEDED".to_owned(),
        output_text_len: 5,
    };
    let task_changed = TaskStateChangedPayload {
        task_id: "task-1".to_owned(),
        from_state: "RUNNING".to_owned(),
        to_state: "COMPLETED".to_owned(),
        reason: "assistant turn completed".to_owned(),
    };
    let context = ContextSignalEmittedPayload {
        task_id: "task-1".to_owned(),
        pressure_state: "OK".to_owned(),
        used_context_units: 0,
        max_context_units: 0,
        note: "context accounting not yet enabled".to_owned(),
    };
    let tool_requested = ToolCallRequestedPayload {
        tool_call_id: "call-1".to_owned(),
        task_id: "task-1".to_owned(),
        tool_name: "native.echo".to_owned(),
    };
    let tool_started = ToolCallStartedPayload {
        tool_call_id: "call-1".to_owned(),
        task_id: "task-1".to_owned(),
        tool_name: "native.echo".to_owned(),
    };
    let tool_completed = ToolCallCompletedPayload {
        tool_call_id: "call-1".to_owned(),
        task_id: "task-1".to_owned(),
        tool_name: "native.echo".to_owned(),
        outcome: "SUCCEEDED".to_owned(),
        output_json: "{\"text\":\"hello\"}".to_owned(),
    };
    let approval_resolved = ApprovalResolvedPayload {
        approval_request_id: "approval-1".to_owned(),
        task_id: "task-1".to_owned(),
        decision: "APPROVED".to_owned(),
        note: "ok".to_owned(),
    };

    assert_eq!(interrupted.reason, "operator request");
    assert_eq!(resumed.resumed_from, "INTERRUPTED");
    assert_eq!(delta.delta_text, "hello");
    assert_eq!(model_started.provider, "stub");
    assert_eq!(model_completed.output_text_len, 5);
    assert_eq!(task_changed.to_state, "COMPLETED");
    assert_eq!(context.pressure_state, "OK");
    assert_eq!(tool_requested.tool_name, "native.echo");
    assert_eq!(tool_started.task_id, "task-1");
    assert_eq!(tool_completed.tool_name, "native.echo");
    assert_eq!(approval_resolved.task_id, "task-1");
}

#[test]
fn runtime_event_domain_smoke() {
    assert_runtime_event_domain_smoke();
}

#[test]
fn streaming_runtime_event_smoke() {
    assert_runtime_event_domain_smoke();
}

#[test]
fn context_pressure_payload_carries_non_placeholder_accounting() {
    let payload = ContextSignalEmittedPayload {
        task_id: "task-1".to_owned(),
        pressure_state: "WARN".to_owned(),
        used_context_units: 90,
        max_context_units: 100,
        note: "context pressure WARN: 90/100 units; memory=2 projection=persisted replay_events=4"
            .to_owned(),
    };

    assert_eq!(payload.pressure_state, "WARN");
    assert_eq!(payload.used_context_units, 90);
    assert_eq!(payload.max_context_units, 100);
    assert!(payload.note.contains("projection=persisted"));
}

#[test]
fn provider_error_event_payload_classifies_operator_visible_error() {
    let payload = ProviderErrorClassifiedPayload {
        task_id: "task-1".to_owned(),
        provider: "openai-compatible".to_owned(),
        model: "qwen2.5-coder".to_owned(),
        category: "auth_missing".to_owned(),
        message: "missing api key env value for OPENAI_API_KEY".to_owned(),
    };

    assert_eq!(RuntimeEventKind::ProviderErrorClassified.as_str(), "ProviderErrorClassified");
    assert_eq!(payload.category, "auth_missing");
    assert!(payload.message.contains("OPENAI_API_KEY"));
}
