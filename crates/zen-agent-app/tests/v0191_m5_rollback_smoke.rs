use anyhow::Result;
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_app::RuntimeTestBuilder;
use zen_agent_domain::{
    AssistantTurnCompletedPayload, ContextBudgetEnvelope, FrontierRuntimeMode,
    FrontierRuntimePolicyOverride, RuntimeEventId, RuntimeEventKind, RuntimeEventRecord, SessionId,
    UserPromptSubmittedPayload,
};
use zen_agent_ports::{ContextProjectionStorePort, RuntimeEventStorePort};

#[tokio::test]
async fn explicit_canary_kill_switch_and_resume_preserve_durable_frontier_state() -> Result<()> {
    let database_url = temp_database_url("state-preservation");
    let canary = RuntimeTestBuilder::sqlite()
        .with_database_url(database_url.clone())
        .with_frontier_release_default(FrontierRuntimeMode::Legacy)
        .build_memory_aware()
        .await?;
    let started = canary.session().start_session().await?;
    seed_long_history(&database_url, &started.session_id, 14).await?;
    canary
        .upsert_workspace_frontier_runtime_policy_override(
            started.workspace_id.clone(),
            FrontierRuntimePolicyOverride {
                mode: FrontierRuntimeMode::Bounded,
            },
            "operator:m5-canary".to_owned(),
        )
        .await?;

    let bounded = canary
        .build_prompt_context_snapshot_for_test(started.session_id.clone(), "canary-user")
        .await?;
    assert_eq!(bounded.prompt_trace.frontier_effective_mode, "bounded");
    assert_eq!(
        bounded.prompt_trace.frontier_policy_source,
        "workspace_override"
    );
    canary
        .submit_prompt_and_capture_messages(started.session_id.clone(), "canary-user".into())
        .await?;
    drop(canary);

    let store = SqliteRuntimeStateStore::connect(&database_url).await?;
    let session_id = SessionId(Uuid::parse_str(&started.session_id)?);
    let truth_before = store.list_session_events(&session_id).await?;
    let projection_before = store
        .get_latest_session_projection_row_envelope(&session_id)
        .await?
        .expect("canary frontier projection");
    let checkpoint_before = store
        .get_frontier_checkpoint_by_projection_id(&projection_before.token.projection_id)
        .await?
        .expect("canary frontier checkpoint");

    let rollback = RuntimeTestBuilder::sqlite()
        .with_database_url(database_url.clone())
        .with_frontier_release_default(FrontierRuntimeMode::Bounded)
        .with_frontier_kill_switch(true)
        .build_memory_aware()
        .await?;
    let legacy = rollback
        .build_prompt_context_snapshot_for_test(started.session_id.clone(), "rollback-user")
        .await?;
    assert_eq!(legacy.prompt_trace.frontier_effective_mode, "legacy");
    assert_eq!(legacy.prompt_trace.frontier_policy_source, "kill_switch");
    assert_eq!(legacy.prompt_trace.frontier_cas_count, 0);
    assert!(legacy.prompt_trace.frontier_final_guard_required);
    drop(rollback);

    let truth_after_rollback = store.list_session_events(&session_id).await?;
    let projection_after_rollback = store
        .get_latest_session_projection_row_envelope(&session_id)
        .await?
        .expect("frontier projection retained during rollback");
    let checkpoint_after_rollback = store
        .get_frontier_checkpoint_by_projection_id(&projection_before.token.projection_id)
        .await?
        .expect("frontier checkpoint retained during rollback");
    assert_eq!(truth_after_rollback.len(), truth_before.len());
    assert_eq!(
        truth_digest(&truth_after_rollback)?,
        truth_digest(&truth_before)?
    );
    assert_eq!(projection_after_rollback, projection_before);
    assert_eq!(checkpoint_after_rollback, checkpoint_before);

    let resumed = RuntimeTestBuilder::sqlite()
        .with_database_url(database_url)
        .with_frontier_release_default(FrontierRuntimeMode::Bounded)
        .build_memory_aware()
        .await?;
    let resumed_snapshot = resumed
        .build_prompt_context_snapshot_for_test(started.session_id, "resumed-user")
        .await?;
    assert_eq!(
        resumed_snapshot.prompt_trace.frontier_effective_mode,
        "bounded"
    );
    assert_eq!(
        resumed_snapshot.prompt_trace.frontier_policy_source,
        "workspace_override"
    );
    assert!(resumed_snapshot.prompt_trace.frontier_final_guard_required);
    let projection_after_resume = store
        .get_latest_session_projection_row_envelope(&session_id)
        .await?
        .expect("covered frontier retained after resume");
    assert_eq!(projection_after_resume, projection_before);
    Ok(())
}

#[test]
fn rollback_cannot_disable_the_irreducible_overflow_guard() {
    let result = zen_agent_app::evaluate_final_hard_limit_for_test(101, envelope(100), 0, 0);
    assert_eq!(result.state, "context_exhausted");
    assert_eq!(result.reason, "final_hard_limit_exceeded");
}

fn truth_digest(events: &[RuntimeEventRecord]) -> Result<Vec<u8>> {
    let mut hasher = Sha256::new();
    hasher.update(serde_json::to_vec(events)?);
    Ok(hasher.finalize().to_vec())
}

async fn seed_long_history(database_url: &str, session_id: &str, turns: usize) -> Result<()> {
    let store = SqliteRuntimeStateStore::connect(database_url).await?;
    let session_id = SessionId(Uuid::parse_str(session_id)?);
    let mut sequence_no = store
        .summarize_session_events(&session_id)
        .await?
        .last_sequence_no
        .unwrap_or(0)
        + 1;
    for turn in 0..turns {
        store
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(Uuid::new_v4()),
                session_id: session_id.clone(),
                sequence_no,
                event_kind: RuntimeEventKind::UserPromptSubmitted,
                payload_json: serde_json::to_string(&UserPromptSubmittedPayload {
                    turn_id: format!("turn-{turn}"),
                    prompt_text: format!("history-{turn}-{}", "x".repeat(2_000)),
                })?,
                recorded_at: fixed_time(sequence_no),
            })
            .await?;
        sequence_no += 1;
        store
            .append_event(RuntimeEventRecord {
                event_id: RuntimeEventId(Uuid::new_v4()),
                session_id: session_id.clone(),
                sequence_no,
                event_kind: RuntimeEventKind::AssistantTurnCompleted,
                payload_json: serde_json::to_string(&AssistantTurnCompletedPayload {
                    task_id: format!("task-{turn}"),
                    turn_id: format!("turn-{turn}"),
                    assistant_text: format!("assistant-{turn}-{}", "y".repeat(2_000)),
                })?,
                recorded_at: fixed_time(sequence_no),
            })
            .await?;
        sequence_no += 1;
    }
    Ok(())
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

fn fixed_time(sequence_no: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_800_100_000 + sequence_no).expect("fixed time")
}

fn temp_database_url(name: &str) -> String {
    let path = std::env::temp_dir().join(format!("zen-agent-m5-{name}-{}.sqlite3", Uuid::new_v4()));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}
