use zen_agent_client::{
    AggregatedDiagnosticsSnapshot, GoalMemoryLinkSnapshot, SessionDiagnosticsSnapshot,
};
use zen_agent_presentation::{
    project_safe_aggregated_diagnostics, project_safe_session_diagnostics, safe_provider_error,
    PresentationBlock, ProjectionSession, ProjectionWarning,
};

const SENTINELS: [&str; 5] = [
    "Bearer E1_SECRET",
    "password=e1-secret",
    "provider\r\nname",
    "model\tname",
    "note\u{1b}[31m",
];

#[test]
fn provider_error_category_mapping_is_closed_and_exact() {
    let cases = [
        (
            "auth_missing",
            "provider.auth_missing",
            "Provider credentials are not configured",
            false,
        ),
        (
            "auth_rejected",
            "provider.auth_rejected",
            "Provider credentials were rejected",
            false,
        ),
        (
            "rate_limited",
            "provider.rate_limited",
            "Provider rate limit reached",
            true,
        ),
        (
            "timeout",
            "provider.timeout",
            "Provider request timed out",
            true,
        ),
        (
            "http_error",
            "provider.http_error",
            "Provider request failed",
            false,
        ),
        (
            "http_408",
            "provider.http_408",
            "Provider request timed out",
            true,
        ),
        (
            "http_500",
            "provider.http_500",
            "Provider service is temporarily unavailable",
            true,
        ),
        (
            "http_502",
            "provider.http_502",
            "Provider service is temporarily unavailable",
            true,
        ),
        (
            "http_503",
            "provider.http_503",
            "Provider service is temporarily unavailable",
            true,
        ),
        (
            "http_504",
            "provider.http_504",
            "Provider service is temporarily unavailable",
            true,
        ),
        (
            "schema_mismatch",
            "provider.schema_mismatch",
            "Provider response was invalid",
            false,
        ),
        (
            "unsupported_capability",
            "provider.unsupported_capability",
            "Requested provider capability is unsupported",
            false,
        ),
        (
            "prompt_too_long",
            "provider.prompt_too_long",
            "Prompt exceeds provider limits",
            false,
        ),
        (
            "overloaded",
            "provider.overloaded",
            "Provider is temporarily overloaded",
            true,
        ),
        (
            "billing",
            "provider.billing",
            "Provider billing or quota requires attention",
            false,
        ),
        (
            "unknown_provider_error",
            "provider_error.unknown",
            "Provider request failed",
            false,
        ),
        (
            "future.raw.category",
            "provider_error.unknown",
            "Provider request failed",
            false,
        ),
    ];
    for (input, code, summary, retryable) in cases {
        let safe = safe_provider_error(input);
        assert_eq!(safe.code, code, "category={input}");
        assert_eq!(safe.summary, summary, "category={input}");
        assert_eq!(safe.retryable, retryable, "category={input}");
    }
}

#[test]
fn safe_session_diagnostics_omits_raw_provider_error_data_and_controls() {
    let mut snapshot = SessionDiagnosticsSnapshot::empty_for_test();
    snapshot.session.session_id = "session-safe".to_owned();
    snapshot.session.lifecycle_state = "RUNNING".to_owned();
    snapshot.session.workspace_id = "workspace-safe".to_owned();
    snapshot.latest_provider_error_category = Some("future.raw.category".to_owned());
    snapshot.latest_provider_error_message = Some(SENTINELS[0].to_owned());
    snapshot.latest_provider_error_provider = Some(SENTINELS[2].to_owned());
    snapshot.latest_provider_error_model = Some(SENTINELS[3].to_owned());
    snapshot.latest_provider_error_note = Some(SENTINELS[4].to_owned());
    snapshot.active_provider = Some(SENTINELS[1].to_owned());
    snapshot.active_model = Some("api_key=e1-model".to_owned());
    let mut session = ProjectionSession::new("e1:session");
    let document = project_safe_session_diagnostics(&snapshot, &mut session);
    let rendered = format!("{document:?}");
    for sentinel in SENTINELS {
        assert!(!rendered.contains(sentinel), "leaked {sentinel:?}");
    }
    assert!(!rendered.contains("future.raw.category"));
    assert!(!rendered.contains("api_key=e1-model"));
    assert!(!rendered.chars().any(char::is_control));
    assert!(rendered.contains("provider_error.unknown"));
    assert!(rendered.contains("Provider request failed"));
    assert!(rendered.contains("[restricted omitted]"));
    assert!(document
        .warnings
        .contains(&ProjectionWarning::RestrictedOmitted {
            block_kind: "diagnostics.provider_error",
        }));
    let block = match &document.blocks[0] {
        PresentationBlock::Diagnostics(block) => block,
        other => panic!("unexpected block: {other:?}"),
    };
    let keys = block
        .fields
        .iter()
        .map(|field| field.key)
        .collect::<Vec<_>>();
    assert!(!keys.contains(&"active_provider"));
    assert!(!keys.contains(&"active_model"));
    assert!(!keys.contains(&"provider_error_message"));
}

#[test]
fn safe_aggregated_diagnostics_uses_only_allowlisted_redacted_fields() {
    let mut snapshot = empty_aggregate();
    snapshot.scope_kind = "workspace\r\n".to_owned();
    snapshot.session_id = Some("session-safe".to_owned());
    snapshot.latest_task_id = Some("password=e1-task".to_owned());
    snapshot.latest_autonomy_decision_kind = Some("Bearer OMIT_AUTONOMY".to_owned());
    snapshot.toolsets = vec!["Bearer OMIT_TOOLSET".to_owned()];
    snapshot.degraded_sections = vec!["network\tdegraded".to_owned()];
    snapshot.goal_memory_links.push(GoalMemoryLinkSnapshot {
        goal_memory_link_id: "link-1".to_owned(),
        goal_id: "goal-1".to_owned(),
        kind: "evidence".to_owned(),
        source_id: "source-1".to_owned(),
        source_description: "Bearer OMIT_DESCRIPTION".to_owned(),
    });
    let mut session = ProjectionSession::new("e1:aggregate");
    let document = project_safe_aggregated_diagnostics(&snapshot, &mut session);
    let rendered = format!("{document:?}");
    for omitted in [
        "OMIT_AUTONOMY",
        "OMIT_TOOLSET",
        "OMIT_DESCRIPTION",
        "password=e1-task",
    ] {
        assert!(!rendered.contains(omitted), "leaked {omitted}");
    }
    assert!(!rendered.chars().any(char::is_control));
    assert!(rendered.contains("restricted_detail"));
    assert!(rendered.contains("[restricted omitted]"));
    assert!(document
        .warnings
        .contains(&ProjectionWarning::RestrictedOmitted {
            block_kind: "diagnostics.aggregate_detail",
        }));
    let block = match &document.blocks[0] {
        PresentationBlock::Diagnostics(block) => block,
        other => panic!("unexpected block: {other:?}"),
    };
    let keys = block
        .fields
        .iter()
        .map(|field| field.key)
        .collect::<Vec<_>>();
    assert!(!keys.contains(&"latest_autonomy_decision_kind"));
    assert!(!keys.contains(&"toolsets"));
    assert!(!keys.contains(&"source_description"));
}

fn empty_aggregate() -> AggregatedDiagnosticsSnapshot {
    AggregatedDiagnosticsSnapshot {
        scope_kind: String::new(),
        session_id: None,
        goal_id: None,
        channel_adapter_id: None,
        active_goal_id: None,
        latest_task_id: None,
        latest_channel_adapter_id: None,
        latest_channel_thread_id: None,
        latest_channel_message_id: None,
        latest_channel_delivery_state: None,
        latest_autonomy_decision_kind: None,
        latest_draft_status: None,
        latest_draft_task_id: None,
        follow_up_count: 0,
        ready_follow_up_count: 0,
        watch_trigger_count: 0,
        goal_memory_link_count: 0,
        memory_evidence_chunk_count: 0,
        memory_evidence_pending_review_count: 0,
        latest_memory_evidence_chunk_id: None,
        latest_memory_evidence_source_kind: None,
        latest_memory_evidence_lifecycle_state: None,
        memory_evidence_degraded_reason: None,
        learning_intent_count: 0,
        pending_learning_intent_count: 0,
        latest_learning_intent_kind: None,
        latest_learning_intent_state: None,
        latest_learning_route_target: None,
        learning_degraded_reason: None,
        latest_prompt_guard_verdict: None,
        latest_prompt_guard_reason_code: None,
        latest_tool_compaction_rule_id: None,
        latest_tool_compaction_original_bytes: None,
        latest_tool_compaction_compacted_bytes: None,
        latest_tool_compaction_reason: None,
        tool_compaction_degraded_reason: None,
        tool_registered_count: 0,
        tool_visible_count: 0,
        tool_conflict_count: 0,
        toolsets: Vec::new(),
        schedule_intent_count: 0,
        pending_schedule_intent_count: 0,
        latest_schedule_intent_id: None,
        latest_schedule_intent_state: None,
        latest_schedule_next_due_at: None,
        schedule_intent_degraded_reason: None,
        recurring_trigger_count: 0,
        due_recurring_trigger_count: 0,
        latest_recurring_trigger_id: None,
        latest_recurring_next_due_at: None,
        latest_recurring_last_fired_at: None,
        latest_scheduler_gate_policy: None,
        latest_scheduler_gate_reason: None,
        recurring_trigger_degraded_reason: None,
        scheduled_automation_run_count: 0,
        latest_scheduled_automation_run_id: None,
        latest_scheduled_automation_state: None,
        latest_scheduled_automation_kind: None,
        latest_scheduled_automation_autonomy_decision_kind: None,
        latest_scheduled_automation_delivery_attempt_id: None,
        latest_scheduled_automation_tool_call_id: None,
        latest_scheduled_automation_approval_request_id: None,
        scheduled_automation_degraded_reason: None,
        degraded_sections: Vec::new(),
        goal_memory_links: Vec::new(),
    }
}

#[test]
fn diagnostics_preview_source_has_no_legacy_or_direct_io_dependency() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    for relative in ["src/views/diagnostics.rs", "src/effect/executor.rs"] {
        let source = std::fs::read_to_string(root.join(relative)).expect("diagnostics source");
        for forbidden in [
            "zen_agent_tui::",
            "dashboard::",
            "snapshot_lines",
            "render_session_diagnostics",
            "render_aggregated_diagnostics",
            "event::poll",
            "EnterAlternateScreen",
        ] {
            assert!(
                !source.contains(forbidden),
                "{relative} contains forbidden dependency {forbidden}"
            );
        }
    }
}
