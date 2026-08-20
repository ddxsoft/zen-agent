use zen_agent_domain::{
    classify_recovery, deterministic_retry_delay_ms, AssistantTurnFailedPayload,
    AssistantTurnInterruptedPayload, ModelAttemptIdentity, ModelCallStartedPayload,
    ModelFallbackSelectedPayload, ModelOutputEvidence, ModelReliabilityPolicy,
    ModelRetryScheduledPayload, NormalizedProviderError, ProviderClientRebuiltPayload,
    ProviderErrorClassifiedPayload, RecoveryDisposition, RuntimeEventKind,
};

#[test]
fn defaults_enable_bounded_transient_recovery_but_disable_fallback() {
    let policy = ModelReliabilityPolicy::default();

    assert!(policy.transient_recovery_enabled);
    assert_eq!(policy.max_attempts_per_provider, 3);
    assert_eq!(policy.max_total_attempts, 5);
    assert_eq!(policy.base_delay_ms, 500);
    assert_eq!(policy.max_delay_ms, 5_000);
    assert_eq!(policy.client_rebuild_after_failures, Some(2));
    assert!(!policy.fallback_enabled);
}

#[test]
fn transient_failures_retry_then_rebuild_at_the_configured_threshold() {
    let policy = ModelReliabilityPolicy::default();
    let error = NormalizedProviderError::timeout("read timed out");

    assert_eq!(
        classify_recovery(&policy, &error, ModelOutputEvidence::empty(), 1, 1),
        RecoveryDisposition::RetrySameProvider,
    );
    assert_eq!(
        classify_recovery(&policy, &error, ModelOutputEvidence::empty(), 2, 2),
        RecoveryDisposition::RebuildThenRetry,
    );
}

#[test]
fn classification_is_fail_closed_and_honors_output_gates() {
    let policy = ModelReliabilityPolicy::default();
    let timeout = NormalizedProviderError::timeout("stream idle timeout");

    assert_eq!(
        classify_recovery(
            &policy,
            &timeout,
            ModelOutputEvidence::visible_text(4),
            1,
            1,
        ),
        RecoveryDisposition::InterruptPreservingPartial,
    );
    assert_eq!(
        classify_recovery(
            &policy,
            &timeout,
            ModelOutputEvidence::completed_tool_calls(1),
            1,
            1,
        ),
        RecoveryDisposition::AcceptCompleteToolCalls,
    );
    assert_eq!(
        classify_recovery(
            &policy,
            &timeout,
            ModelOutputEvidence::incomplete_tool_fragment(),
            1,
            1,
        ),
        RecoveryDisposition::RetrySameProvider,
    );
    assert_eq!(
        classify_recovery(
            &policy,
            &NormalizedProviderError::unknown("unclassified"),
            ModelOutputEvidence::empty(),
            1,
            1,
        ),
        RecoveryDisposition::Fail,
    );
}

#[test]
fn retry_category_table_and_budgets_are_closed() {
    let mut policy = ModelReliabilityPolicy::default();
    for category in [
        "timeout",
        "connect_error",
        "read_error",
        "connection_reset",
        "temporary_dns",
        "temporary_tls",
        "rate_limited",
        "http_408",
        "http_500",
        "http_502",
        "http_503",
        "http_504",
        "overloaded",
        "busy",
    ] {
        let error = NormalizedProviderError::transport(category, "bounded diagnostic");
        assert_eq!(
            classify_recovery(&policy, &error, ModelOutputEvidence::empty(), 1, 1),
            RecoveryDisposition::RetrySameProvider,
            "category {category}",
        );
    }

    for category in [
        "auth_rejected",
        "billing",
        "schema_mismatch",
        "unsupported_capability",
        "policy_failure",
        "approval_failure",
        "sandbox_failure",
        "tool_failure",
    ] {
        let error = NormalizedProviderError::transport(category, "bounded diagnostic");
        assert_eq!(
            classify_recovery(&policy, &error, ModelOutputEvidence::empty(), 1, 1),
            RecoveryDisposition::Fail,
            "category {category}",
        );
    }

    let timeout = NormalizedProviderError::timeout("timeout");
    assert_eq!(
        classify_recovery(&policy, &timeout, ModelOutputEvidence::empty(), 3, 5),
        RecoveryDisposition::Fail,
    );
    policy.fallback_enabled = true;
    assert_eq!(
        classify_recovery(&policy, &timeout, ModelOutputEvidence::empty(), 3, 3),
        RecoveryDisposition::SelectFallback,
    );
    policy.transient_recovery_enabled = false;
    assert_eq!(
        classify_recovery(&policy, &timeout, ModelOutputEvidence::empty(), 1, 1),
        RecoveryDisposition::Fail,
    );
}

#[test]
fn cancellation_and_prompt_compaction_precede_transient_recovery() {
    let policy = ModelReliabilityPolicy {
        transient_recovery_enabled: false,
        ..ModelReliabilityPolicy::default()
    };

    assert_eq!(
        classify_recovery(
            &policy,
            &NormalizedProviderError::transport("cancelled", "cancelled"),
            ModelOutputEvidence::empty(),
            1,
            1,
        ),
        RecoveryDisposition::Cancel,
    );
    assert_eq!(
        classify_recovery(
            &policy,
            &NormalizedProviderError::prompt_too_long("context overflow"),
            ModelOutputEvidence::empty(),
            1,
            1,
        ),
        RecoveryDisposition::CompactThenRetry,
    );
    assert_eq!(
        classify_recovery(
            &policy,
            &NormalizedProviderError::prompt_too_long("context overflow"),
            ModelOutputEvidence::empty(),
            3,
            5,
        ),
        RecoveryDisposition::Fail,
    );
}

#[test]
fn retry_delay_is_deterministic_and_retry_after_is_clamped() {
    let policy = ModelReliabilityPolicy::default();
    let id = ModelAttemptIdentity::new("turn-1", "call-1", 2, 0);

    let first = deterministic_retry_delay_ms(&policy, &id, None);
    let second = deterministic_retry_delay_ms(&policy, &id, None);
    assert_eq!(first, second);
    assert!((1_000..=5_000).contains(&first));
    assert_eq!(
        deterministic_retry_delay_ms(&policy, &id, Some(60_000)),
        5_000,
    );
}

#[test]
fn normalized_provider_error_preserves_structured_status_metadata() -> anyhow::Result<()> {
    let error = NormalizedProviderError::http_status(503, Some(2_000));
    assert_eq!(error.category, "http_503");
    assert_eq!(error.status_code, Some(503));
    assert_eq!(error.retry_after_ms, Some(2_000));

    let legacy: NormalizedProviderError =
        serde_json::from_str(r#"{"category":"timeout","message":"old","operator_note":"retry"}"#)?;
    assert_eq!(legacy.status_code, None);
    assert_eq!(legacy.retry_after_ms, None);
    Ok(())
}

#[test]
fn new_runtime_events_and_extended_payloads_roundtrip() -> anyhow::Result<()> {
    assert_eq!(
        RuntimeEventKind::ModelRetryScheduled.as_str(),
        "ModelRetryScheduled"
    );
    assert_eq!(
        RuntimeEventKind::ProviderClientRebuilt.as_str(),
        "ProviderClientRebuilt"
    );
    assert_eq!(
        RuntimeEventKind::ModelFallbackSelected.as_str(),
        "ModelFallbackSelected"
    );
    assert_eq!(
        RuntimeEventKind::AssistantTurnInterrupted.as_str(),
        "AssistantTurnInterrupted"
    );
    assert_eq!(
        RuntimeEventKind::AssistantTurnFailed.as_str(),
        "AssistantTurnFailed"
    );

    roundtrip(ModelRetryScheduledPayload {
        task_id: "task-1".into(),
        turn_id: "turn-1".into(),
        model_call_id: "call-1".into(),
        next_attempt_no: 2,
        delay_ms: 1_000,
        category: "timeout".into(),
        remaining_total_attempts: 3,
    })?;
    roundtrip(ProviderClientRebuiltPayload {
        task_id: "task-1".into(),
        model_call_id: "call-1".into(),
        old_generation: 0,
        new_generation: 1,
        reason: "failure_threshold".into(),
    })?;
    roundtrip(ModelFallbackSelectedPayload {
        task_id: "task-1".into(),
        model_call_id: "call-1".into(),
        source_route: "primary".into(),
        destination_route: "fallback-0".into(),
        reason: "primary_exhausted".into(),
    })?;
    roundtrip(AssistantTurnInterruptedPayload {
        task_id: "task-1".into(),
        turn_id: "turn-1".into(),
        category: "timeout".into(),
        display_message: "模型响应中断".into(),
        partial_text: "partial".into(),
        partial_output_preserved: true,
        recovery_path: "primary".into(),
    })?;
    roundtrip(AssistantTurnFailedPayload {
        task_id: "task-1".into(),
        turn_id: "turn-1".into(),
        category: "timeout".into(),
        exhausted: true,
        recovery_path: "primary".into(),
        provider: "stub".into(),
        model: "stub".into(),
        display_message: "请求超时".into(),
    })?;

    let started: ModelCallStartedPayload =
        serde_json::from_str(r#"{"task_id":"task-1","provider":"stub","model":"stub"}"#)?;
    assert_eq!(started.model_call_id, "");
    assert_eq!(started.attempt_no, 0);
    assert!(!started.is_fallback);

    let classified: ProviderErrorClassifiedPayload = serde_json::from_str(
        r#"{"task_id":"task-1","provider":"stub","model":"stub","category":"timeout","message":"timeout"}"#,
    )?;
    assert_eq!(classified.attempt_id, "");
    assert!(!classified.retryable);
    assert!(!classified.visible_output_committed);
    Ok(())
}

fn roundtrip<T>(value: T) -> anyhow::Result<()>
where
    T: serde::Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
{
    let encoded = serde_json::to_string(&value)?;
    let decoded: T = serde_json::from_str(&encoded)?;
    assert_eq!(decoded, value);
    Ok(())
}
