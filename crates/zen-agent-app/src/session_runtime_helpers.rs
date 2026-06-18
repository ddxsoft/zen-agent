fn build_experience_snapshot(record: ExperienceRecord) -> ExperienceRecordSnapshot {
    ExperienceRecordSnapshot {
        experience_id: record.experience_id.0.to_string(),
        session_id: record.session_id.0.to_string(),
        task_id: record.task_id.0.to_string(),
        outcome: record.outcome.as_str().to_owned(),
        extraction_status: record.extraction_status.as_str().to_owned(),
        source_first_sequence_no: record.source_first_sequence_no,
        source_last_sequence_no: record.source_last_sequence_no,
        summary: record.summary,
        signals: record
            .signals
            .into_iter()
            .map(|signal| signal.kind.as_str().to_owned())
            .collect(),
        confidence: record.confidence,
    }
}

fn build_learning_intent_snapshot(intent: LearningIntent) -> LearningIntentSnapshot {
    LearningIntentSnapshot {
        learning_intent_id: intent.learning_intent_id.0.to_string(),
        workspace_id: intent.workspace_id,
        kind: intent.kind.as_str().to_owned(),
        proposed_content: intent.proposed_content,
        confidence: intent.confidence,
        risk_label: intent.risk_label.as_str().to_owned(),
        dedupe_key: intent.dedupe_key,
        review_state: intent.review_state.as_str().to_owned(),
        source_session_id: intent.source_session_id.map(|id| id.0.to_string()),
        source_task_id: intent.source_task_id.map(|id| id.0.to_string()),
        source_goal_id: intent.source_goal_id,
        source_links: intent
            .source_links
            .into_iter()
            .map(|source| LearningIntentSourceSnapshot {
                source_kind: source.source_kind.as_str().to_owned(),
                source_id: source.source_id,
            })
            .collect(),
        route_result: intent
            .route_result
            .map(|route| LearningIntentRouteResultSnapshot {
                target: route.target.as_str().to_owned(),
                target_id: route.target_id,
                status: route.status,
                degraded_reason: route.degraded_reason,
            }),
    }
}

fn build_profile_fact_snapshot(fact: ProfileFact) -> ProfileFactSnapshot {
    ProfileFactSnapshot {
        profile_fact_id: fact.profile_fact_id.0.to_string(),
        profile_key: fact.profile_key,
        workspace_id: fact.workspace_id,
        kind: fact.kind.as_str().to_owned(),
        scope: fact.scope.as_str().to_owned(),
        state: fact.state.as_str().to_owned(),
        value: fact.value,
        explanation: fact.explanation,
        confidence: fact.confidence,
        stable_evidence_count: fact.stable_evidence_count,
        source_experience_ids: fact
            .source_experience_ids
            .into_iter()
            .map(|id| id.0.to_string())
            .collect(),
        disabled_reason: fact.disabled_reason,
    }
}

fn derive_profile_key(experience: &ExperienceRecord, task_input_text: &str) -> Option<String> {
    let lower = task_input_text.to_ascii_lowercase();
    if lower.contains("concise") && lower.contains("plan") {
        Some("preference.output.concise_plans".to_owned())
    } else if experience
        .signals
        .iter()
        .any(|signal| signal.kind.as_str() == "approval_denied")
    {
        Some("risk.approval.denied_actions".to_owned())
    } else if lower.contains("cargo test")
        || lower.contains("pytest")
        || lower.contains("workspace")
    {
        Some("workspace.default.validation_commands".to_owned())
    } else {
        None
    }
}

fn latest_assistant_text(runtime_events: &[RuntimeEventRecord]) -> Option<String> {
    runtime_events.iter().rev().find_map(|event| {
        if event.event_kind != RuntimeEventKind::AssistantTurnCompleted {
            return None;
        }
        serde_json::from_str::<AssistantTurnCompletedPayload>(&event.payload_json)
            .ok()
            .map(|payload| payload.assistant_text)
    })
}

fn first_experience_source_id(intent: &LearningIntent) -> Option<ExperienceRecordId> {
    intent
        .source_links
        .iter()
        .find(|source| source.source_kind == LearningIntentSourceKind::ExperienceRecord)
        .and_then(|source| Uuid::parse_str(&source.source_id).ok())
        .map(ExperienceRecordId)
}

fn degraded_learning_route(
    target: LearningIntentRouteTarget,
    reason: impl Into<String>,
) -> LearningIntentRouteResult {
    LearningIntentRouteResult {
        target,
        target_id: None,
        status: "DEGRADED".to_owned(),
        degraded_reason: Some(reason.into()),
    }
}

fn build_recovery_note(
    prompt_context: &crate::session::workflow::replay::SessionPromptContext,
    memory_recall_state: &str,
    memory_recall_count: usize,
    memory_recall_note: &str,
    memory_recall_error: Option<MemoryFailureCategory>,
) -> String {
    let mut note = match prompt_context.through_sequence_no {
        Some(through_sequence_no) => format!(
            "projection={} through={} memory_recall={}",
            prompt_context.projection_source, through_sequence_no, memory_recall_state
        ),
        None => format!(
            "projection={} memory_recall={}",
            prompt_context.projection_source, memory_recall_state
        ),
    };
    if let Some(layer) = prompt_context.checkpoint_layer.as_deref() {
        note.push_str(" checkpoint=");
        note.push_str(layer);
        if let Some((first, last)) = prompt_context.checkpoint_source_range {
            note.push_str(" source_range=");
            note.push_str(&first.to_string());
            note.push_str("..");
            note.push_str(&last.to_string());
        }
    }
    note.push_str(" memory_recall_count=");
    note.push_str(&memory_recall_count.to_string());
    note.push_str(" memory_recall_note=");
    note.push_str(memory_recall_note);
    if let Some(error_category) = memory_recall_error {
        note.push_str(" memory_recall_error=");
        note.push_str(error_category.as_str());
    }
    note
}

fn classify_memory_error_category(message: &str) -> MemoryFailureCategory {
    let lower = message.to_ascii_lowercase();
    if lower.contains("sqlite") || lower.contains("database") || lower.contains("sql") {
        MemoryFailureCategory::Store
    } else if lower.contains("validation") || lower.contains("invalid") || lower.contains("must ") {
        MemoryFailureCategory::Validation
    } else if lower.contains("io") || lower.contains("path") || lower.contains("file") {
        MemoryFailureCategory::Io
    } else {
        MemoryFailureCategory::Unknown
    }
}

fn latest_provider_error_payload(
    events: &[RuntimeEventRecord],
) -> Option<ProviderErrorClassifiedPayload> {
    events
        .iter()
        .rev()
        .find(|event| event.event_kind == RuntimeEventKind::ProviderErrorClassified)
        .and_then(|event| {
            serde_json::from_str::<ProviderErrorClassifiedPayload>(&event.payload_json).ok()
        })
}

fn latest_provider_usage_payload(
    events: &[RuntimeEventRecord],
) -> Option<ProviderUsageRecordedPayload> {
    events.iter().rev().find_map(|event| {
        if event.event_kind != RuntimeEventKind::ProviderUsageRecorded {
            return None;
        }
        serde_json::from_str::<ProviderUsageRecordedPayload>(&event.payload_json).ok()
    })
}

fn format_provider_usage_calibration(payload: &ProviderUsageRecordedPayload) -> String {
    format!(
        "provider={} model={} total={}",
        payload.provider,
        payload.model,
        option_u32_label(payload.total_tokens)
    )
}

fn option_u32_label(value: Option<u32>) -> String {
    value
        .map(|value| value.to_string())
        .unwrap_or_else(|| "unknown".to_owned())
}

fn build_draft_resume_prompt(
    goal: &StewardshipGoal,
    follow_up: &FollowUpTask,
    trigger: &FollowUpTriggerEvidence,
    channel_evidence: Option<&ChannelPromptEvidenceSnapshot>,
) -> String {
    let mut prompt = format!(
        concat!(
            "DRAFT FOLLOW-UP RESUME\n",
            "goal_id: {}\n",
            "goal_title: {}\n",
            "follow_up_task_id: {}\n",
            "action_summary: {}\n",
            "ready_reason: {}\n",
            "trigger_kind: {}\n",
            "trigger_evidence: {}\n",
            "Create an operator-visible draft reply. Do not execute tools. Do not send externally."
        ),
        goal.goal_id.0,
        goal.title,
        follow_up.follow_up_task_id.0,
        follow_up.action_summary,
        follow_up.ready_reason,
        trigger.trigger_kind,
        trigger.trigger_evidence,
    );
    if let Some(channel_evidence) = channel_evidence {
        prompt.push_str(&format!(
            "\nchannel_adapter_id: {}\nexternal_thread_id: {}\nexternal_message_id: {}",
            channel_evidence.adapter_id,
            channel_evidence.external_thread_id,
            channel_evidence.external_message_id
        ));
    }
    prompt
}

pub(crate) fn scheduled_automation_dedupe_key(trigger: &WatchTrigger) -> String {
    format!(
        "WATCH_TRIGGER:{}:RUN:{}",
        trigger.watch_trigger_id.0, trigger.run_count
    )
}

#[allow(dead_code)]
fn build_scheduled_automation_prompt(
    goal: &StewardshipGoal,
    follow_up: &FollowUpTask,
    trigger: &WatchTrigger,
    schedule_intent: &ScheduleIntent,
) -> String {
    format!(
        concat!(
            "SCHEDULED AUTOMATION\n",
            "goal_id: {}\n",
            "goal_title: {}\n",
            "follow_up_task_id: {}\n",
            "action_summary: {}\n",
            "watch_trigger_id: {}\n",
            "trigger_run_count: {}\n",
            "target_action: {}\n",
            "target_channel_id: {}\n",
            "allowed_tools: {}\n",
            "Use only delivery, tool, approval, autonomy, audit, sandbox, and budget gates."
        ),
        goal.goal_id.0,
        goal.title,
        follow_up.follow_up_task_id.0,
        schedule_intent.action_summary,
        trigger.watch_trigger_id.0,
        trigger.run_count,
        schedule_intent.target_action.as_str(),
        schedule_intent
            .target_channel_id
            .as_deref()
            .unwrap_or_default(),
        schedule_intent.allowed_tools.join(","),
    )
}

#[allow(dead_code)]
fn scheduled_tool_prompt(tool_name: &str) -> String {
    let input = match tool_name {
        "native.echo" => serde_json::json!({"text": "scheduled automation audit"}),
        "native.fs.read" => serde_json::json!({"path": "scheduled-automation.txt"}),
        "native.fs.write" => {
            serde_json::json!({"path": "scheduled-automation.txt", "content": "scheduled"})
        }
        "native.shell.run" => serde_json::json!({"command": "echo scheduled"}),
        "legacy.echo" => serde_json::json!({"text": "scheduled automation audit"}),
        _ => serde_json::json!({}),
    };
    format!("tool:{tool_name} {input}")
}

fn is_terminal_task_state(state: &TaskLifecycleState) -> bool {
    matches!(
        state,
        TaskLifecycleState::Completed | TaskLifecycleState::Failed | TaskLifecycleState::Canceled
    )
}

