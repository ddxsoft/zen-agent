use anyhow::Result;
use serde_json::Value;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    ExperienceExtractionStatus, ExperienceOutcome, ExperienceRecord, ExperienceRecordId,
    LearningSignal, LearningSignalKind, RuntimeEventKind, RuntimeEventRecord, SessionId, TaskId,
    TaskLifecycleState, TaskRecord,
};

pub(crate) fn build_experience_record_from_terminal_task(
    session_id: SessionId,
    task: &TaskRecord,
    runtime_events: &[RuntimeEventRecord],
    latest_tool_outcome: Option<&str>,
    latest_provider_error_category: Option<&str>,
    now: OffsetDateTime,
) -> Result<ExperienceRecord> {
    let mut signals = Vec::new();
    let outcome = match task.lifecycle_state {
        TaskLifecycleState::Completed => {
            signals.push(LearningSignal {
                kind: LearningSignalKind::TaskSucceeded,
                detail: "task_state=COMPLETED".to_owned(),
            });
            ExperienceOutcome::Succeeded
        }
        TaskLifecycleState::Failed => {
            signals.push(LearningSignal {
                kind: LearningSignalKind::TaskFailed,
                detail: "task_state=FAILED".to_owned(),
            });
            ExperienceOutcome::Failed
        }
        TaskLifecycleState::Canceled => ExperienceOutcome::Abandoned,
        TaskLifecycleState::WaitingApproval => {
            signals.push(LearningSignal {
                kind: LearningSignalKind::ApprovalPending,
                detail: "task_state=WAITING_APPROVAL".to_owned(),
            });
            ExperienceOutcome::Blocked
        }
        _ => {
            signals.push(LearningSignal {
                kind: LearningSignalKind::OperatorCorrection,
                detail: format!("task_state={}", task.lifecycle_state.as_str()),
            });
            ExperienceOutcome::Abandoned
        }
    };

    if latest_tool_outcome == Some("FAILED") || has_failed_tool_event(runtime_events, &task.task_id)
    {
        signals.push(LearningSignal {
            kind: LearningSignalKind::ToolFailed,
            detail: "tool_outcome=FAILED".to_owned(),
        });
    }
    if latest_provider_error_category.is_some()
        || has_provider_error_event(runtime_events, &task.task_id)
    {
        signals.push(LearningSignal {
            kind: LearningSignalKind::ProviderFailed,
            detail: latest_provider_error_category
                .map(|v| format!("provider_error={v}"))
                .unwrap_or_else(|| "provider_error=classified".to_owned()),
        });
    }
    if runtime_events
        .iter()
        .any(|event| event.event_kind == RuntimeEventKind::SessionResumed)
    {
        signals.push(LearningSignal {
            kind: LearningSignalKind::SessionResumed,
            detail: "session_resumed".to_owned(),
        });
    }
    if has_degraded_recovery_signal(runtime_events, &task.task_id) {
        signals.push(LearningSignal {
            kind: LearningSignalKind::RecoveryDegraded,
            detail: "recovery_state=degraded".to_owned(),
        });
    }
    if task.lifecycle_state == TaskLifecycleState::Canceled
        && has_approval_denied_event(runtime_events, &task.task_id)
    {
        signals.push(LearningSignal {
            kind: LearningSignalKind::ApprovalDenied,
            detail: "approval_decision=DENIED".to_owned(),
        });
    }
    if has_approval_remembered_event(runtime_events, &task.task_id) {
        signals.push(LearningSignal {
            kind: LearningSignalKind::ApprovalRemembered,
            detail: "approval_remembered".to_owned(),
        });
    }

    let task_specific_first = runtime_events
        .iter()
        .find(|event| event_task_id_matches(event, &task.task_id))
        .map(|event| event.sequence_no);
    let source_first_sequence_no = task_specific_first
        .or_else(|| runtime_events.first().map(|event| event.sequence_no))
        .unwrap_or(1);
    let source_last_sequence_no = runtime_events
        .last()
        .map(|event| event.sequence_no)
        .unwrap_or(source_first_sequence_no);
    let signal_names = signals
        .iter()
        .map(|signal| signal.kind.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let summary = format!(
        "Task {} ended as {} with signals: {}",
        task.task_id.0,
        outcome.as_str(),
        signal_names
    );

    let record = ExperienceRecord {
        experience_id: ExperienceRecordId(Uuid::new_v4()),
        session_id,
        task_id: task.task_id.clone(),
        outcome,
        extraction_status: ExperienceExtractionStatus::Extracted,
        source_first_sequence_no,
        source_last_sequence_no,
        summary,
        signals,
        confidence: 100,
        created_at: now,
        updated_at: now,
    };
    record.validate()?;
    Ok(record)
}

fn has_failed_tool_event(runtime_events: &[RuntimeEventRecord], task_id: &TaskId) -> bool {
    runtime_events.iter().any(|event| {
        event.event_kind == RuntimeEventKind::ToolCallCompleted
            && event_task_id_matches(event, task_id)
            && payload_field_matches(event, "outcome", "FAILED")
    })
}

fn has_provider_error_event(runtime_events: &[RuntimeEventRecord], task_id: &TaskId) -> bool {
    runtime_events.iter().any(|event| {
        event.event_kind == RuntimeEventKind::ProviderErrorClassified
            && event_task_id_matches(event, task_id)
    })
}

fn has_degraded_recovery_signal(runtime_events: &[RuntimeEventRecord], task_id: &TaskId) -> bool {
    runtime_events.iter().any(|event| {
        event.event_kind == RuntimeEventKind::ContextSignalEmitted
            && event_task_id_matches(event, task_id)
            && event.payload_json.to_ascii_lowercase().contains("degraded")
    })
}

fn has_approval_denied_event(runtime_events: &[RuntimeEventRecord], task_id: &TaskId) -> bool {
    runtime_events.iter().any(|event| {
        event.event_kind == RuntimeEventKind::ApprovalResolved
            && event_task_id_matches(event, task_id)
            && payload_field_matches(event, "decision", "DENIED")
    })
}

fn has_approval_remembered_event(runtime_events: &[RuntimeEventRecord], task_id: &TaskId) -> bool {
    runtime_events.iter().any(|event| {
        matches!(
            event.event_kind,
            RuntimeEventKind::ApprovalRememberedDecisionApplied
                | RuntimeEventKind::ApprovalRememberedDecisionRejected
        ) && event_task_id_matches(event, task_id)
    })
}

fn event_task_id_matches(event: &RuntimeEventRecord, task_id: &TaskId) -> bool {
    let Ok(value) = serde_json::from_str::<Value>(&event.payload_json) else {
        return false;
    };
    value
        .get("task_id")
        .and_then(Value::as_str)
        .map(|value| value == task_id.0.to_string())
        .unwrap_or(false)
}

fn payload_field_matches(event: &RuntimeEventRecord, field: &str, expected: &str) -> bool {
    let Ok(value) = serde_json::from_str::<Value>(&event.payload_json) else {
        return false;
    };
    value
        .get(field)
        .and_then(Value::as_str)
        .map(|value| value == expected)
        .unwrap_or(false)
}
