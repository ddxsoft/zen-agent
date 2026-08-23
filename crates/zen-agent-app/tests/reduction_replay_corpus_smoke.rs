use anyhow::{Context, Result};
use serde::Deserialize;
use std::collections::BTreeSet;
use std::path::Path;
use zen_agent_domain::{
    AssistantTurnInterruptedPayload, ContextBudgetEnvelope, ContextGuardState,
    ContextReductionPolicy, ModelMessage, ReductionApplyMetadata, ReductionApplyMode,
    ReductionInvocation, ReductionOutcome, ReductionStageId, RuntimeEventId, RuntimeEventKind,
    RuntimeEventRecord, SessionId, ToolCallCompletedPayload,
};

const MANIFEST_PATH: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/reduction_replay_corpus/manifest.json"
);

#[derive(Debug, Deserialize)]
struct ReplayCorpusManifest {
    schema_version: u32,
    entries: Vec<ReplayCorpusEntry>,
}

#[derive(Debug, Deserialize)]
struct ReplayCorpusEntry {
    name: String,
    scenario: String,
    invocation: String,
    expect_apply: bool,
    expect_on_beats_off: bool,
    expect_context_exhausted_off: bool,
    expect_context_exhausted_on: bool,
    expect_replay_skip: bool,
    min_effective_units_drop: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ReplayCorpusRunMetrics {
    fixture_name: String,
    apply_mode: String,
    effective_units_before: u32,
    effective_units_after: u32,
    context_exhausted: bool,
    replay_skip: bool,
    truth_event_seed: Vec<TruthEventDigest>,
}

#[test]
fn stage_failure_below_hard_limit_fails_open_to_provider() {
    let messages = vec![ModelMessage::user("bounded")];
    let stage = zen_agent_app::adapt_stage_error_for_test(
        ReductionStageId::Microcompact,
        messages.clone(),
        "raw stage failure must stay local",
    );
    assert_eq!(stage.control, "continue_unchanged");
    assert_eq!(
        stage.degraded_reason.as_deref(),
        Some("stage_failed_continue")
    );
    assert_eq!(stage.messages, messages);

    let guard = zen_agent_app::evaluate_final_hard_limit_for_test(99, envelope(100), 0, 1);
    assert_eq!(guard.state, "safe");
    let provider_call_count = usize::from(guard.state == "safe");
    assert_eq!(provider_call_count, 1);
}

#[test]
fn stage_failure_above_hard_limit_fails_closed_before_provider() {
    let stage = zen_agent_app::adapt_stage_error_for_test(
        ReductionStageId::Microcompact,
        vec![ModelMessage::user("oversize")],
        "raw stage failure must stay local",
    );
    assert_eq!(
        stage.degraded_reason.as_deref(),
        Some("stage_failed_continue")
    );

    let guard = zen_agent_app::evaluate_final_hard_limit_for_test(101, envelope(100), 0, 1);
    assert_eq!(guard.state, "context_exhausted");
    let provider_call_count = usize::from(guard.state == "safe");
    assert_eq!(provider_call_count, 0);
}

#[test]
fn breaker_open_above_hard_limit_fails_closed_before_provider() {
    let mut metadata = ReductionApplyMetadata::no_apply(101);
    metadata.degraded_reason = Some("breaker_open".to_owned());
    let stage = zen_agent_app::adapt_transcript_stage_metadata_for_test(
        vec![ModelMessage::user("oversize")],
        metadata,
    );
    assert_eq!(stage.control, "skip");
    assert_eq!(stage.skip_reason.as_deref(), Some("breaker_open"));

    let guard = zen_agent_app::evaluate_final_hard_limit_for_test(101, envelope(100), 0, 0);
    assert_eq!(guard.state, "context_exhausted");
    assert_ne!(guard.state, "safe");
}

fn envelope(hard_input_limit_units: u32) -> ContextBudgetEnvelope {
    ContextBudgetEnvelope {
        provider_window_units: u32::MAX,
        effective_window_units: u32::MAX,
        requested_output_units: 0,
        output_reserve_units: 0,
        provider_input_capacity_units: u32::MAX,
        tool_schema_reserve_units: 0,
        protocol_overhead_units: 0,
        safety_margin_units: 0,
        hard_input_limit_units,
        candidate_capacity_units: hard_input_limit_units,
        soft_trigger_units: hard_input_limit_units.saturating_sub(1),
        estimator_revision: 1,
        degraded_reason: None,
    }
}

#[test]
fn reliability_interrupted_terminal_replays_category_and_partial_marker() -> Result<()> {
    let session_id = SessionId(uuid::Uuid::new_v4());
    let event = RuntimeEventRecord {
        event_id: RuntimeEventId(uuid::Uuid::new_v4()),
        session_id,
        sequence_no: 1,
        event_kind: RuntimeEventKind::AssistantTurnInterrupted,
        payload_json: serde_json::to_string(&AssistantTurnInterruptedPayload {
            task_id: "task-1".to_owned(),
            turn_id: "turn-1".to_owned(),
            category: "timeout".to_owned(),
            display_message: "模型请求超时".to_owned(),
            partial_text: "partial".to_owned(),
            partial_output_preserved: true,
            recovery_path: "partial_output_preserved".to_owned(),
        })?,
        recorded_at: time::OffsetDateTime::from_unix_timestamp(1_700_000_000)?,
    };
    let projection =
        zen_agent_app::project_assistant_terminal(&[event])?.expect("terminal projection");
    assert_eq!(projection.category, "timeout");
    assert_eq!(projection.partial_text, "partial");
    assert!(projection.partial_output_preserved);
    Ok(())
}

#[test]
fn reliability_old_failed_payload_without_new_fields_still_replays() -> Result<()> {
    let event = RuntimeEventRecord {
        event_id: RuntimeEventId(uuid::Uuid::new_v4()),
        session_id: SessionId(uuid::Uuid::new_v4()),
        sequence_no: 1,
        event_kind: RuntimeEventKind::AssistantTurnFailed,
        payload_json: "{}".to_owned(),
        recorded_at: time::OffsetDateTime::from_unix_timestamp(1_700_000_000)?,
    };
    let projection =
        zen_agent_app::project_assistant_terminal(&[event])?.expect("terminal projection");
    assert_eq!(projection.category, "failed");
    assert!(!projection.partial_output_preserved);
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Ord, PartialOrd)]
struct TruthEventDigest {
    kind: String,
    payload_json: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ReplayCorpusComparisonReport {
    fixture_name: String,
    off_units_after: u32,
    on_units_before: u32,
    on_units_after: u32,
    unit_delta: i64,
    on_beats_off: bool,
    apply_mode: String,
    context_exhausted_off: bool,
    context_exhausted_on: bool,
    replay_skip: bool,
    pass: bool,
}

impl ReplayCorpusComparisonReport {
    fn sanitized_summary(&self) -> String {
        format!(
            "fixture={} apply_mode={} off_after={} on_before={} on_after={} delta={} on_beats_off={} context_exhausted_off={} context_exhausted_on={} replay_skip={} pass={}",
            self.fixture_name,
            self.apply_mode,
            self.off_units_after,
            self.on_units_before,
            self.on_units_after,
            self.unit_delta,
            self.on_beats_off,
            self.context_exhausted_off,
            self.context_exhausted_on,
            self.replay_skip,
            self.pass
        )
    }
}

fn load_manifest() -> Result<ReplayCorpusManifest> {
    let raw = std::fs::read_to_string(MANIFEST_PATH)
        .with_context(|| format!("read corpus manifest {MANIFEST_PATH}"))?;
    serde_json::from_str(&raw).context("parse corpus manifest")
}

fn truth_event_seed_from_payloads(
    event_payloads: &[(&'static str, String)],
) -> Vec<TruthEventDigest> {
    event_payloads
        .iter()
        .filter(|(kind, _)| {
            matches!(
                *kind,
                "UserPromptSubmitted" | "AssistantTurnCompleted" | "ToolCallCompleted"
            )
        })
        .map(|(kind, payload_json)| TruthEventDigest {
            kind: (*kind).to_owned(),
            payload_json: payload_json.clone(),
        })
        .collect()
}

fn reduction_off_policy() -> ContextReductionPolicy {
    ContextReductionPolicy::default()
}

fn reduction_on_policy() -> ContextReductionPolicy {
    ContextReductionPolicy {
        new_reduction_stages_enabled: true,
        microcompact_enabled: true,
        deterministic_autocompact_enabled: true,
        compaction_trigger_percent: 60,
        ..ContextReductionPolicy::default()
    }
}

fn apply_mode_label(apply_mode: ReductionApplyMode) -> String {
    apply_mode.canonical_name().to_owned()
}

fn compare_entry_on_off(entry: &ReplayCorpusEntry) -> Result<ReplayCorpusComparisonReport> {
    let off = run_entry(entry, reduction_off_policy())?;
    let on = run_entry(entry, reduction_on_policy())?;

    assert_eq!(
        off.truth_event_seed, on.truth_event_seed,
        "truth-event input seed changed for {}",
        entry.name
    );

    let unit_delta = on.effective_units_before as i64 - on.effective_units_after as i64;
    let on_beats_off = on.effective_units_after < off.effective_units_after;
    let apply_pass = if entry.expect_apply {
        unit_delta >= entry.min_effective_units_drop as i64
            && on.apply_mode != ReductionApplyMode::NoApply.canonical_name()
    } else {
        true
    };
    let pass = on.effective_units_after <= on.effective_units_before
        && off.context_exhausted == entry.expect_context_exhausted_off
        && on.context_exhausted == entry.expect_context_exhausted_on
        && on.replay_skip == entry.expect_replay_skip
        && apply_pass
        && (!entry.expect_on_beats_off || on_beats_off);

    Ok(ReplayCorpusComparisonReport {
        fixture_name: entry.name.clone(),
        off_units_after: off.effective_units_after,
        on_units_before: on.effective_units_before,
        on_units_after: on.effective_units_after,
        unit_delta,
        on_beats_off,
        apply_mode: on.apply_mode,
        context_exhausted_off: off.context_exhausted,
        context_exhausted_on: on.context_exhausted,
        replay_skip: on.replay_skip,
        pass,
    })
}

fn run_entry(
    entry: &ReplayCorpusEntry,
    policy: ContextReductionPolicy,
) -> Result<ReplayCorpusRunMetrics> {
    match entry.name.as_str() {
        "tool_loop_single_apply_microcompact" => {
            assert_eq!(
                entry.scenario,
                "tool_loop_recheck_single_invocation_microcompact"
            );
            assert_eq!(entry.invocation, "tool_loop_recheck");
            run_tool_loop_single_apply_microcompact(entry, policy)
        }
        "hard_limit_compaction_disabled" => {
            assert_eq!(
                entry.scenario,
                "submit_prompt_hard_limit_disabled_compaction"
            );
            assert_eq!(entry.invocation, "submit_prompt");
            run_hard_limit_compaction_disabled(entry, policy)
        }
        "replay_baseline_covered" => {
            assert_eq!(entry.scenario, "submit_prompt_replay_guard_skip");
            assert_eq!(entry.invocation, "submit_prompt");
            run_replay_baseline_covered(entry, policy)
        }
        "multi_stage_projection_microcompact" => {
            assert_eq!(entry.scenario, "submit_prompt_projection_then_microcompact");
            assert_eq!(entry.invocation, "submit_prompt");
            run_multi_stage_projection_microcompact(entry, policy)
        }
        other => anyhow::bail!("unsupported replay corpus entry {other}"),
    }
}

fn run_tool_loop_single_apply_microcompact(
    entry: &ReplayCorpusEntry,
    policy: ContextReductionPolicy,
) -> Result<ReplayCorpusRunMetrics> {
    let large_tool_output = format!(
        "{{\"stdout\":\"{} repeated_tool_noise diagnostic diagnostic diagnostic\"}}",
        "noise ".repeat(400)
    );
    let messages = vec![
        ModelMessage::system("system"),
        ModelMessage::user("before tool"),
        ModelMessage::tool(
            "tool-1",
            Some("shell".to_owned()),
            large_tool_output.clone(),
        ),
        ModelMessage::user("current prompt must remain"),
    ];
    let event_payloads = vec![
        (
            "ToolCallCompleted",
            serde_json::to_string(&ToolCallCompletedPayload {
                tool_call_id: "tool-1".to_owned(),
                task_id: "task-1".to_owned(),
                turn_id: String::new(),
                tool_name: "shell".to_owned(),
                outcome: "SUCCEEDED".to_owned(),
                output_json: large_tool_output,
                output_projection_json: None,
            })?,
        ),
        (
            "ToolCallCompleted",
            serde_json::to_string(&ToolCallCompletedPayload {
                tool_call_id: "tool-2".to_owned(),
                task_id: "task-2".to_owned(),
                turn_id: String::new(),
                tool_name: "shell".to_owned(),
                outcome: "SUCCEEDED".to_owned(),
                output_json: serde_json::json!({
                    "stdout": "noise noise noise repeated_tool_noise"
                })
                .to_string(),
                output_projection_json: None,
            })?,
        ),
    ];
    let truth_event_seed = truth_event_seed_from_payloads(&event_payloads);
    let outcome = zen_agent_app::reduce_messages_with_production_context_and_events_for_test(
        messages,
        policy,
        ReductionInvocation::ToolLoopRecheck,
        None,
        vec![],
        Some(75),
        event_payloads,
    )?;

    Ok(metrics_from_outcome(
        entry,
        apply_mode_label(outcome.apply_metadata.apply_mode),
        outcome.apply_metadata.effective_units_before,
        outcome.apply_metadata.effective_units_after,
        matches!(outcome.outcome, ReductionOutcome::ContextExhausted { .. }),
        outcome.stage.as_deref() == Some("replay_sequence_guard")
            && outcome.outcome == ReductionOutcome::NoOp,
        truth_event_seed,
    ))
}

fn run_hard_limit_compaction_disabled(
    entry: &ReplayCorpusEntry,
    mut policy: ContextReductionPolicy,
) -> Result<ReplayCorpusRunMetrics> {
    policy.hard_limit_percent = 90;
    let session_id = SessionId(uuid::Uuid::from_u128(0x104));
    let now = time::OffsetDateTime::from_unix_timestamp(1_700_000_000)?;
    let mut guard_state = ContextGuardState::new(session_id, now);
    guard_state.compaction_disabled = true;

    let outcome = zen_agent_app::reduce_messages_with_production_context_for_test(
        vec![ModelMessage::user("too much context")],
        policy,
        ReductionInvocation::SubmitPrompt,
        Some(guard_state),
        vec![],
        Some(95),
    )?;

    Ok(metrics_from_outcome(
        entry,
        apply_mode_label(outcome.apply_metadata.apply_mode),
        outcome.apply_metadata.effective_units_before,
        outcome.apply_metadata.effective_units_after,
        matches!(outcome.outcome, ReductionOutcome::ContextExhausted { .. }),
        outcome.stage.as_deref() == Some("replay_sequence_guard")
            && outcome.outcome == ReductionOutcome::NoOp,
        Vec::new(),
    ))
}

fn run_replay_baseline_covered(
    entry: &ReplayCorpusEntry,
    policy: ContextReductionPolicy,
) -> Result<ReplayCorpusRunMetrics> {
    let event_payloads = vec![
        (
            "UserPromptSubmitted",
            serde_json::to_string(&zen_agent_domain::UserPromptSubmittedPayload {
                turn_id: String::new(),
                prompt_text: "current_task_goal: finish replay guard".to_owned(),
            })?,
        ),
        (
            "AssistantTurnCompleted",
            serde_json::to_string(&zen_agent_domain::AssistantTurnCompletedPayload {
                task_id: String::new(),
                turn_id: String::new(),
                assistant_text: "completed_steps: compacted already".to_owned(),
            })?,
        ),
    ];
    let truth_event_seed = truth_event_seed_from_payloads(&event_payloads);
    let outcome = zen_agent_app::reduce_messages_with_production_context_and_events_for_test(
        vec![ModelMessage::user("call-time compaction candidate")],
        policy,
        ReductionInvocation::SubmitPrompt,
        None,
        vec![(1, 2)],
        Some(85),
        event_payloads,
    )?;

    Ok(metrics_from_outcome(
        entry,
        apply_mode_label(outcome.apply_metadata.apply_mode),
        outcome.apply_metadata.effective_units_before,
        outcome.apply_metadata.effective_units_after,
        matches!(outcome.outcome, ReductionOutcome::ContextExhausted { .. }),
        outcome
            .skipped_reasons
            .iter()
            .any(|reason| reason == "replay_range_covered"),
        truth_event_seed,
    ))
}

fn run_multi_stage_projection_microcompact(
    entry: &ReplayCorpusEntry,
    policy: ContextReductionPolicy,
) -> Result<ReplayCorpusRunMetrics> {
    let session_id = SessionId(uuid::Uuid::new_v4());
    let event_payloads = (2..=7)
        .map(|sequence_no| {
            Ok((
                "ToolCallCompleted",
                serde_json::to_string(&ToolCallCompletedPayload {
                    tool_call_id: format!("tool-{sequence_no}"),
                    task_id: format!("task-{sequence_no}"),
                    turn_id: String::new(),
                    tool_name: "native.echo".to_owned(),
                    outcome: "SUCCEEDED".to_owned(),
                    output_json: serde_json::json!({
                        "contract_kind": "tool_succeeded",
                        "truncated": true,
                        "stdout": "repeated_tool_noise repeated_tool_noise repeated_tool_noise repeated_tool_noise",
                        "summary": "repeated_tool_noise"
                    })
                    .to_string(),
                    output_projection_json: None,
                })?,
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    let runtime_events = event_payloads
        .iter()
        .enumerate()
        .map(|(index, (_, payload_json))| RuntimeEventRecord {
            event_id: RuntimeEventId(uuid::Uuid::new_v4()),
            session_id: session_id.clone(),
            sequence_no: (index + 2) as i64,
            event_kind: RuntimeEventKind::ToolCallCompleted,
            payload_json: payload_json.clone(),
            recorded_at: time::OffsetDateTime::from_unix_timestamp(1_700_000_000)
                .expect("fixed timestamp"),
        })
        .collect();
    let messages = vec![
        ModelMessage::system("system"),
        ModelMessage::user("prior context"),
        ModelMessage::tool(
            "tool-2",
            Some("native.echo".to_owned()),
            "repeated_tool_noise ".repeat(180),
        ),
        ModelMessage::tool(
            "tool-7",
            Some("native.echo".to_owned()),
            "projection_candidate ".repeat(180),
        ),
        ModelMessage::user("current prompt"),
    ];
    let outcome = zen_agent_app::run_composable_reduction_pipeline_for_test(
        messages,
        session_id,
        policy,
        90,
        100,
        runtime_events,
        vec![("tool-7".to_owned(), "bounded projection".to_owned())],
        Vec::new(),
    )?;
    if !outcome.applied_stages.is_empty() {
        assert_eq!(
            outcome.applied_stages,
            vec!["tool_projection_reload", "microcompact"]
        );
    }

    Ok(metrics_from_outcome(
        entry,
        apply_mode_label(outcome.apply_metadata.apply_mode),
        outcome.apply_metadata.effective_units_before,
        outcome.apply_metadata.effective_units_after,
        matches!(outcome.outcome, ReductionOutcome::ContextExhausted { .. }),
        outcome
            .skipped_reasons
            .iter()
            .any(|reason| reason == "replay_range_covered"),
        truth_event_seed_from_payloads(&event_payloads),
    ))
}

fn metrics_from_outcome(
    entry: &ReplayCorpusEntry,
    apply_mode: String,
    effective_units_before: u32,
    effective_units_after: u32,
    context_exhausted: bool,
    replay_skip: bool,
    truth_event_seed: Vec<TruthEventDigest>,
) -> ReplayCorpusRunMetrics {
    ReplayCorpusRunMetrics {
        fixture_name: entry.name.clone(),
        apply_mode,
        effective_units_before,
        effective_units_after,
        context_exhausted,
        replay_skip,
        truth_event_seed,
    }
}

#[test]
fn replay_corpus_manifest_loads_all_entries() -> Result<()> {
    let manifest = load_manifest()?;
    assert_eq!(manifest.schema_version, 1);

    let names = manifest
        .entries
        .iter()
        .map(|entry| entry.name.as_str())
        .collect::<BTreeSet<_>>();
    for required in [
        "tool_loop_single_apply_microcompact",
        "hard_limit_compaction_disabled",
        "replay_baseline_covered",
        "multi_stage_projection_microcompact",
    ] {
        assert!(names.contains(required), "missing corpus entry {required}");
        let fixture_dir = Path::new(MANIFEST_PATH)
            .parent()
            .expect("manifest parent")
            .join(required);
        assert!(
            fixture_dir.exists(),
            "missing fixture directory {fixture_dir:?}"
        );
    }
    Ok(())
}

#[test]
fn replay_corpus_on_off_reduction_comparison_passes() -> Result<()> {
    let manifest = load_manifest()?;
    let reports = manifest
        .entries
        .iter()
        .map(compare_entry_on_off)
        .collect::<Result<Vec<_>>>()?;

    assert_eq!(reports.len(), manifest.entries.len());
    for report in &reports {
        assert!(
            report.pass,
            "comparison failed: {}",
            report.sanitized_summary()
        );
        let summary = report.sanitized_summary();
        assert!(!summary.contains("SECRET"));
        assert!(!summary.contains("stdout"));
        assert!(!summary.contains("prompt_text"));
        assert!(!summary.contains("output_json"));
    }
    Ok(())
}

#[test]
fn replay_corpus_preserves_truth_event_seed() -> Result<()> {
    let manifest = load_manifest()?;
    for entry in &manifest.entries {
        let off = run_entry(entry, reduction_off_policy())?;
        let on = run_entry(entry, reduction_on_policy())?;
        assert_eq!(
            off.truth_event_seed, on.truth_event_seed,
            "truth-event input seed changed for {}",
            entry.name
        );
        assert!(
            on.truth_event_seed.iter().all(|event| {
                matches!(
                    event.kind.as_str(),
                    "UserPromptSubmitted" | "AssistantTurnCompleted" | "ToolCallCompleted"
                )
            }),
            "truth seed comparison must not include diagnostics/projection events"
        );
    }
    Ok(())
}
