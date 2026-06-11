#[tokio::test]
async fn runtime_architecture_registers_all_v0825_services() -> anyhow::Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;

    assert_eq!(
        service.runtime_service_names_for_test(),
        vec![
            "session",
            "turn",
            "task",
            "tool",
            "prompt_execution",
            "memory",
            "prompt_context",
            "learning",
            "channel",
            "stewardship",
            "autonomy",
            "extensions",
            "readiness",
            "diagnostics",
        ]
    );
    Ok(())
}

#[tokio::test]
async fn runtime_coordinator_registers_migrated_session_commands() -> anyhow::Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;
    let snapshot = service.runtime_architecture_snapshot_for_test();

    assert!(snapshot.coordinator_initialized);
    assert_eq!(snapshot.business_command_count, 8);
    Ok(())
}

#[test]
fn new_runtime_services_do_not_depend_on_legacy_runtime_or_full_container() {
    let service_files = [
        "app/services/session.rs",
        "app/services/turn.rs",
        "app/services/task.rs",
        "app/services/tool.rs",
        "app/services/memory.rs",
        "app/services/prompt_context.rs",
        "app/services/learning.rs",
        "app/services/channel.rs",
        "app/services/stewardship.rs",
        "app/services/autonomy.rs",
        "app/services/extensions.rs",
        "app/services/readiness.rs",
        "app/services/diagnostics.rs",
    ];

    for file in service_files {
        let source = app_source(file);
        assert!(
            !source.contains("SessionRuntimeAppService"),
            "{file} must not depend on compatibility runtime"
        );
        assert!(
            !source.contains("RuntimeDependencyHandles"),
            "{file} must receive only minimal deps"
        );
        assert!(
            !source.contains("RuntimeCoordinator"),
            "{file} must not depend on coordinator"
        );
    }
}

#[test]
fn coordinator_does_not_import_external_store_ports() {
    let source = app_source("app/coordinator.rs");
    assert!(!source.contains("zen_agent_ports"));
    assert!(!source.contains("StorePort"));
    assert!(!source.contains("_store"));
}

#[test]
fn coordinator_does_not_import_store_ports() {
    let source = app_source("app/coordinator.rs");
    assert!(!source.contains("StorePort"));
    assert!(!source.contains("zen_agent_ports"));
}

#[test]
fn core_services_do_not_reference_compatibility_runtime() {
    for file in [
        "app/services/session.rs",
        "app/services/turn.rs",
        "app/services/task.rs",
        "app/services/tool.rs",
    ] {
        let source = app_source(file);
        assert!(
            !source.contains("SessionRuntimeAppService"),
            "{file} must not depend on compatibility runtime"
        );
        assert!(
            !source.contains("RuntimeArchitecture"),
            "{file} must not depend on runtime architecture"
        );
        assert!(
            !source.contains("RuntimeServices"),
            "{file} must not depend on full service graph"
        );
    }
}

#[test]
fn core_runtime_contracts_are_declared_as_object_safe_trait_boundaries() {
    let source = app_source("app/contracts.rs");
    for contract in [
        "trait RuntimeEventJournal: Send + Sync",
        "trait SessionRuntimeReader: Send + Sync",
        "trait TaskRuntime: Send + Sync",
        "trait TaskCommands: Send + Sync",
        "trait ApprovalCommands: Send + Sync",
        "trait ModelTurnGateway: Send + Sync",
        "trait ToolRuntime: Send + Sync",
        "trait PromptContextSources: Send + Sync",
        "trait RuntimeSideEffects: Send + Sync",
        "trait CoreRuntimeObservers: Send + Sync",
    ] {
        assert!(source.contains(contract), "missing contract: {contract}");
    }
    assert!(!source.contains("SessionRuntimeAppService"));
    assert!(!source.contains("RuntimeDependencyHandles"));
}

#[test]
fn turn_service_has_bounded_prompt_context_sources_dependency() {
    let turn_service = app_source("app/services/turn.rs");
    assert!(
        turn_service.contains("PromptContextSources"),
        "TurnService must depend on the bounded read-only prompt context source contract"
    );
    assert!(
        turn_service.contains("context_sources: Option<Arc<dyn PromptContextSources>>"),
        "TurnServiceDeps must carry prompt context sources as an object-safe boundary"
    );
    assert!(
        !turn_service.contains("SessionRuntimeAppService"),
        "TurnService must not read prompt context through compatibility runtime"
    );
    assert!(
        turn_service.contains("load_prompt_context"),
        "TurnService must expose a bounded prompt context loading entrypoint"
    );
    assert!(
        turn_service.contains(".load(input).await"),
        "TurnService must consume PromptContextSources instead of only wiring it"
    );

    let composition = app_source("app/composition.rs");
    assert!(
        composition.contains("context_sources: Some("),
        "RuntimeServices must wire a prompt context source provider into TurnService"
    );
    assert!(
        composition.contains("async fn load_prompt_context"),
        "RuntimeArchitecture must expose an internal prompt context loading entrypoint"
    );
    assert!(
        composition.contains("self.services.turn.load_prompt_context(input).await"),
        "RuntimeArchitecture prompt context loading must delegate through TurnService"
    );
}

#[test]
fn prompt_context_service_owns_read_only_profile_memory_sources() {
    let source = app_source("app/services/prompt_context.rs");
    for source_port in [
        "MemoryStorePort",
        "MemoryEvidenceStorePort",
        "ProfileFactStorePort",
        "SkillRegistryStorePort",
    ] {
        assert!(
            source.contains(source_port),
            "PromptContextService must own read-only source port: {source_port}"
        );
    }
    assert!(
        source.contains("list_active_profile_facts_for_context"),
        "PromptContextService must load active profile facts for prompt context"
    );
    assert!(
        source.contains("impl PromptContextSources for PromptContextService"),
        "PromptContextService must implement the object-safe prompt context contract"
    );
}

#[test]
fn prompt_context_snapshot_uses_runtime_prompt_context_sources() {
    let runtime = app_source("session_runtime.rs");
    assert!(
        runtime.contains("runtime_architecture") && runtime.contains(".load_prompt_context"),
        "prompt context snapshot construction must load sources through RuntimeArchitecture"
    );
    assert!(
        runtime.contains("prompt_context_sources.profile_facts"),
        "profile facts must come from PromptContextSources"
    );
    assert!(
        runtime.contains("prompt_context_sources.skill_blocks"),
        "lifecycle skill blocks must come from PromptContextSources"
    );
    assert!(
        runtime.contains("prompt_context_sources.memory_evidence"),
        "prompt memory evidence must come from PromptContextSources"
    );
    assert!(
        runtime.contains("prompt_context_sources.memory_recall_state"),
        "memory recall state must come from PromptContextSources"
    );
    assert!(
        runtime.contains("prompt_context_sources.memory_recall_citations"),
        "memory recall citations must come from PromptContextSources"
    );
    let prompt_snapshot_body = runtime
        .split("async fn build_prompt_context_snapshot_from_parts")
        .nth(1)
        .and_then(|tail| {
            tail.split("pub async fn build_prompt_context_snapshot_for_test")
                .next()
        })
        .expect("prompt context snapshot body");
    assert!(
        !prompt_snapshot_body.contains("recall_memories_for_context"),
        "prompt snapshot construction must not call memory recall directly"
    );
}

#[test]
fn prompt_execution_workflow_module_exists_and_runtime_delegates_to_it() {
    let workflow = app_source("session/workflow/prompt_execution.rs");
    assert!(
        workflow.contains("PromptExecutionWorkflow"),
        "prompt execution workflow must expose a migration container"
    );

    let session_mod = app_source("session/mod.rs");
    assert!(
        session_mod.contains("pub mod prompt_execution"),
        "session workflow module must register prompt_execution"
    );

    let runtime = app_source("session_runtime.rs");
    assert!(
        runtime.contains("prompt_execution::"),
        "compatibility runtime must delegate prompt execution behavior to workflow module"
    );
    assert!(
        workflow.contains("channel_prompt_evidence_snapshot"),
        "prompt execution workflow must own channel prompt evidence snapshot construction"
    );
    assert!(
        workflow.contains("channel_prompt_evidence_recorded_payload"),
        "prompt execution workflow must own channel prompt evidence recorded payload construction"
    );
    assert!(
        workflow.contains("gateway_ingress_received_payload"),
        "prompt execution workflow must own gateway ingress payload construction"
    );
    assert!(
        workflow.contains("user_prompt_submitted_payload"),
        "prompt execution workflow must own user prompt submitted payload construction"
    );
    assert!(
        workflow.contains("task_created_payload"),
        "prompt execution workflow must own prompt task created payload construction"
    );
    assert!(
        workflow.contains("skill_context_skipped_payload"),
        "prompt execution workflow must own skill context skipped payload construction"
    );
    assert!(
        workflow.contains("skill_context_attached_payload"),
        "prompt execution workflow must own skill context attached payload construction"
    );
    assert!(
        workflow.contains("prompt_guard_verdict_recorded_payload"),
        "prompt execution workflow must own prompt guard verdict payload construction"
    );
    assert!(
        workflow.contains("model_call_started_payload"),
        "prompt execution workflow must own model call started payload construction"
    );
    assert!(
        workflow.contains("provider_error_classified_payload"),
        "prompt execution workflow must own provider error classified payload construction"
    );
    assert!(
        workflow.contains("model_call_completed_payload"),
        "prompt execution workflow must own model call completed payload construction"
    );
    assert!(
        workflow.contains("assistant_delta_payload"),
        "prompt execution workflow must own assistant delta payload construction"
    );
    assert!(
        workflow.contains("assistant_thinking_delta_payload"),
        "prompt execution workflow must own assistant thinking delta payload construction"
    );
    assert!(
        workflow.contains("provider_usage_recorded_payload"),
        "prompt execution workflow must own provider usage payload construction"
    );
    assert!(
        workflow.contains("provider_cost_estimated_payload"),
        "prompt execution workflow must own provider cost payload construction"
    );
    assert!(
        workflow.contains("assistant_turn_completed_payload"),
        "prompt execution workflow must own assistant turn completed payload construction"
    );
    assert!(
        workflow.contains("task_state_changed_payload"),
        "prompt execution workflow must own task state changed payload construction"
    );
    assert!(
        workflow.contains("approval_required_payload"),
        "prompt execution workflow must own approval required payload construction"
    );
    assert!(
        workflow.contains("context_signal_emitted_payload"),
        "prompt execution workflow must own hot-path context signal payload construction"
    );
    assert!(
        workflow.contains("memory_write_context_signal_emitted_payload"),
        "prompt execution workflow must own memory write context signal payload construction"
    );
    assert!(
        workflow.contains("draft_follow_up_resume_blocked_payload"),
        "prompt execution workflow must own draft follow-up blocked payload construction"
    );
    assert!(
        workflow.contains("draft_follow_up_resume_created_payload"),
        "prompt execution workflow must own draft follow-up created payload construction"
    );
    assert!(
        workflow.contains("draft_follow_up_resume_approval_escalated_payload"),
        "prompt execution workflow must own draft follow-up approval payload construction"
    );
    let submit_body = runtime
        .split("async fn submit_prompt_for_session")
        .nth(1)
        .and_then(|tail| tail.split("async fn build_prompt_context_snapshot").next())
        .expect("submit prompt body");
    assert!(
        submit_body.contains("PromptExecutionWorkflow::channel_prompt_evidence_snapshot"),
        "submit flow must delegate channel evidence snapshot construction to workflow"
    );
    assert!(
        !submit_body.contains("ChannelPromptEvidenceSnapshot {"),
        "submit flow must not construct channel evidence snapshots inline"
    );
    assert!(
        submit_body.contains("PromptExecutionWorkflow::channel_prompt_evidence_recorded_payload"),
        "submit flow must delegate channel evidence recorded payload construction to workflow"
    );
    assert!(
        !submit_body.contains("ChannelPromptEvidenceRecordedPayload {"),
        "submit flow must not construct channel evidence recorded payloads inline"
    );
    assert!(
        submit_body.contains("PromptExecutionWorkflow::gateway_ingress_received_payload"),
        "submit flow must delegate gateway ingress payload construction to workflow"
    );
    assert!(
        !submit_body.contains("GatewayIngressReceivedPayload {"),
        "submit flow must not construct gateway ingress payloads inline"
    );
    assert!(
        submit_body.contains("PromptExecutionWorkflow::user_prompt_submitted_payload"),
        "submit flow must delegate user prompt submitted payload construction to workflow"
    );
    assert!(
        !submit_body.contains("UserPromptSubmittedPayload {"),
        "submit flow must not construct user prompt submitted payloads inline"
    );
    assert!(
        submit_body.contains("PromptExecutionWorkflow::task_created_payload"),
        "submit flow must delegate prompt task created payload construction to workflow"
    );
    assert!(
        !submit_body.contains("TaskCreatedPayload {"),
        "submit flow must not construct prompt task created payloads inline"
    );
    assert!(
        submit_body.contains("PromptExecutionWorkflow::skill_context_skipped_payload"),
        "submit flow must delegate skill context skipped payload construction to workflow"
    );
    assert!(
        !submit_body.contains("SkillContextSkippedPayload {"),
        "submit flow must not construct skill context skipped payloads inline"
    );
    assert!(
        submit_body.contains("PromptExecutionWorkflow::skill_context_attached_payload"),
        "submit flow must delegate skill context attached payload construction to workflow"
    );
    assert!(
        !submit_body.contains("SkillContextAttachedPayload {"),
        "submit flow must not construct skill context attached payloads inline"
    );
    let guard_body = runtime
        .split("async fn evaluate_prompt_guard_for_task")
        .nth(1)
        .and_then(|tail| tail.split("async fn compact_tool_output_for_replay").next())
        .expect("prompt guard evaluation body");
    assert!(
        guard_body.contains("PromptExecutionWorkflow::prompt_guard_verdict_recorded_payload"),
        "prompt guard evaluation must delegate verdict payload construction to workflow"
    );
    assert!(
        !guard_body.contains("PromptGuardVerdictRecordedPayload {"),
        "prompt guard evaluation must not construct verdict payloads inline"
    );
    let engine = app_source("app/services/prompt_execution.rs");
    let engine_model_loop_body = engine
        .split("async fn execute_model_turn_loop")
        .nth(1)
        .and_then(|tail| tail.split("async fn prepare_inline_submit").next())
        .expect("engine model turn loop body");
    assert!(
        engine_model_loop_body.contains("PromptExecutionWorkflow::model_call_started_payload"),
        "model turn loop must delegate model call started payload construction to workflow"
    );
    assert!(
        !engine_model_loop_body.contains("ModelCallStartedPayload {"),
        "model turn loop must not construct model call started payloads inline"
    );
    let provider_recovery_body = runtime
        .split("async fn execute_model_completion_with_reactive_retry")
        .nth(1)
        .and_then(|tail| tail.split("async fn execute_chat_model_request").next())
        .expect("model completion provider recovery body");
    let tool_calls_runtime_port_body = runtime
        .split("ModelToolCallRuntimePort")
        .nth(1)
        .and_then(|tail| {
            tail.split("#[async_trait(?Send)]\r\nimpl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U> PromptSubmitExecutor")
                .next()
        })
        .expect("tool calls runtime port adapter body");
    assert!(
        provider_recovery_body
            .contains("PromptExecutionWorkflow::provider_error_classified_payload"),
        "model completion recovery must delegate provider error payload construction to workflow"
    );
    assert!(
        !provider_recovery_body.contains("ProviderErrorClassifiedPayload {"),
        "model completion recovery must not construct provider error payloads inline"
    );
    assert!(
        tool_calls_runtime_port_body
            .contains("PromptExecutionWorkflow::model_call_completed_payload"),
        "tool calls runtime port adapter must delegate model call completed payload construction to workflow"
    );
    assert!(
        !tool_calls_runtime_port_body.contains("ModelCallCompletedPayload {"),
        "tool calls runtime port adapter must not construct model call completed payloads inline"
    );
    let assistant_persist_body = runtime
        .split("async fn persist_assistant_turn_and_complete_task")
        .nth(1)
        .and_then(|tail| tail.split("async fn append_runtime_event").next())
        .expect("assistant turn persistence body");
    assert!(
        assistant_persist_body.contains("PromptExecutionWorkflow::model_call_completed_payload"),
        "assistant turn persistence must delegate model call completed payload construction to workflow"
    );
    assert!(
        !assistant_persist_body.contains("ModelCallCompletedPayload {"),
        "assistant turn persistence must not construct model call completed payloads inline"
    );
    let chat_request_body = runtime
        .split("async fn execute_chat_model_request")
        .nth(1)
        .and_then(|tail| tail.split("async fn record_provider_usage_and_cost").next())
        .expect("chat model request body");
    assert!(
        chat_request_body.contains("PromptExecutionWorkflow::assistant_delta_payload"),
        "chat model request must delegate assistant delta payload construction to workflow"
    );
    assert!(
        !chat_request_body.contains("AssistantDeltaPayload {"),
        "chat model request must not construct assistant delta payloads inline"
    );
    assert!(
        chat_request_body.contains("PromptExecutionWorkflow::assistant_thinking_delta_payload"),
        "chat model request must delegate assistant thinking delta payload construction to workflow"
    );
    assert!(
        !chat_request_body.contains("AssistantThinkingDeltaPayload {"),
        "chat model request must not construct assistant thinking delta payloads inline"
    );
    assert!(
        assistant_persist_body.contains("PromptExecutionWorkflow::assistant_delta_payload"),
        "assistant turn persistence must delegate assistant delta payload construction to workflow"
    );
    assert!(
        !assistant_persist_body.contains("AssistantDeltaPayload {"),
        "assistant turn persistence must not construct assistant delta payloads inline"
    );
    let provider_usage_body = runtime
        .split("async fn record_provider_usage_and_cost")
        .nth(1)
        .and_then(|tail| {
            tail.split("async fn persist_assistant_turn_and_complete_task")
                .next()
        })
        .expect("provider usage and cost body");
    assert!(
        provider_usage_body.contains("PromptExecutionWorkflow::provider_usage_recorded_payload"),
        "provider usage recording must delegate usage payload construction to workflow"
    );
    assert!(
        !provider_usage_body.contains("ProviderUsageRecordedPayload {"),
        "provider usage recording must not construct usage payloads inline"
    );
    assert!(
        provider_usage_body.contains("PromptExecutionWorkflow::provider_cost_estimated_payload"),
        "provider usage recording must delegate cost payload construction to workflow"
    );
    assert!(
        !provider_usage_body.contains("ProviderCostEstimatedPayload {"),
        "provider usage recording must not construct cost payloads inline"
    );
    assert!(
        assistant_persist_body.contains("PromptExecutionWorkflow::assistant_turn_completed_payload"),
        "assistant turn persistence must delegate assistant turn completed payload construction to workflow"
    );
    assert!(
        !assistant_persist_body.contains("AssistantTurnCompletedPayload {"),
        "assistant turn persistence must not construct assistant turn completed payloads inline"
    );
    let task_state_body = runtime
        .split("async fn append_task_state_changed_event")
        .nth(1)
        .and_then(|tail| {
            tail.split("async fn transition_task_and_record_runtime_event")
                .next()
        })
        .expect("task state changed event body");
    assert!(
        task_state_body.contains("PromptExecutionWorkflow::task_state_changed_payload"),
        "task state event helper must delegate task state payload construction to workflow"
    );
    assert!(
        !task_state_body.contains("TaskStateChangedPayload {"),
        "task state event helper must not construct task state payloads inline"
    );
    let approval_body = runtime
        .split("async fn execute_approval_prompt")
        .nth(1)
        .and_then(|tail| tail.split("async fn register_background_prompt").next())
        .expect("approval prompt body");
    assert!(
        approval_body.contains("PromptExecutionWorkflow::approval_required_payload"),
        "approval prompt must delegate approval required payload construction to workflow"
    );
    assert!(
        !approval_body.contains("ApprovalRequiredPayload {"),
        "approval prompt must not construct approval required payloads inline"
    );
    let context_signal_body = runtime
        .split("async fn emit_context_signal")
        .nth(1)
        .and_then(|tail| tail.split("pub async fn start_session").next())
        .expect("context signal body");
    assert!(
        context_signal_body.contains("PromptExecutionWorkflow::context_signal_emitted_payload"),
        "context signal helper must delegate hot-path context signal payload construction to workflow"
    );
    assert!(
        !context_signal_body.contains("ContextSignalEmittedPayload {"),
        "context signal helper must not construct context signal payloads inline"
    );
    let memory_write_body = runtime
        .split("pub async fn attempt_session_memory_write_for_test")
        .nth(1)
        .and_then(|tail| tail.split("pub async fn interrupt_session").next())
        .expect("memory write diagnostic body");
    assert!(
        memory_write_body.contains("PromptExecutionWorkflow::memory_write_context_signal_emitted_payload"),
        "memory write diagnostic path must delegate context signal payload construction to workflow"
    );
    assert!(
        !memory_write_body.contains("ContextSignalEmittedPayload {"),
        "memory write diagnostic path must not construct context signal payloads inline"
    );
    let draft_resume_body = runtime
        .split("pub async fn draft_resume_follow_up")
        .nth(1)
        .and_then(|tail| tail.split("pub async fn list_ready_follow_ups").next())
        .expect("draft resume body");
    assert!(
        draft_resume_body
            .contains("PromptExecutionWorkflow::draft_follow_up_resume_blocked_payload"),
        "draft resume flow must delegate blocked payload construction to workflow"
    );
    assert!(
        !draft_resume_body.contains("DraftFollowUpResumeBlockedPayload {"),
        "draft resume flow must not construct blocked payloads inline"
    );
    assert!(
        draft_resume_body
            .contains("PromptExecutionWorkflow::draft_follow_up_resume_created_payload"),
        "draft resume flow must delegate created payload construction to workflow"
    );
    assert!(
        !draft_resume_body.contains("DraftFollowUpResumeCreatedPayload {"),
        "draft resume flow must not construct created payloads inline"
    );
    assert!(
        draft_resume_body
            .contains("PromptExecutionWorkflow::draft_follow_up_resume_approval_escalated_payload"),
        "draft resume flow must delegate approval escalation payload construction to workflow"
    );
    assert!(
        !draft_resume_body.contains("DraftFollowUpResumeApprovalEscalatedPayload {"),
        "draft resume flow must not construct approval escalation payloads inline"
    );
    assert!(
        !runtime.contains("legacy_submit_prompt"),
        "Task 9 must not create permanent legacy prompt execution paths"
    );
}

#[test]
fn approved_tool_continuation_is_owned_by_tool_runtime_contract() {
    let contracts = app_source("app/contracts.rs");
    assert!(
        contracts.contains("execute_approved"),
        "approved tool continuation must go through ToolRuntime"
    );
    assert!(
        contracts.contains("ApprovedToolContinuationInput"),
        "approved continuation input must be a shared core DTO"
    );

    let runtime = app_source("session_runtime.rs");
    assert!(
        !runtime.contains("async fn execute_allowed_tool_request"),
        "compatibility runtime must not retain approved tool execution implementation"
    );
}

#[test]
fn prompt_execution_engine_is_wired_through_bounded_service_contracts() {
    let services_mod = app_source("app/services/mod.rs");
    assert!(
        services_mod.contains("pub(crate) mod prompt_execution;"),
        "service module registry must expose prompt execution engine"
    );

    let contracts = app_source("app/contracts.rs");
    assert!(
        contracts.contains("trait SessionRuntimeReader: Send + Sync"),
        "SessionRuntimeReader must exist as a bounded session read contract"
    );
    assert!(
        contracts.contains("trait ModelTurnGateway: Send + Sync"),
        "ModelTurnGateway must exist as a bounded turn contract"
    );
    assert!(
        contracts.contains("trait RuntimeSideEffects: Send + Sync"),
        "RuntimeSideEffects must exist as a staged side-effects contract"
    );
    assert!(
        contracts.contains("trait TaskCommands: Send + Sync"),
        "TaskCommands must exist as a bounded task command contract"
    );
    assert!(
        contracts.contains("trait ApprovalCommands: Send + Sync"),
        "ApprovalCommands must exist as a bounded approval command contract"
    );

    let composition = app_source("app/composition.rs");
    assert!(
        composition.contains("pub prompt_execution: Arc<PromptExecutionEngine>"),
        "RuntimeServices must carry a shared prompt execution engine handle"
    );

    let coordinator = app_source("app/coordinator.rs");
    assert!(
        !coordinator.contains("execute_model_turn_loop")
            && !coordinator.contains("submit_prompt_for_session"),
        "RuntimeCoordinator must not own model/tool loop implementation"
    );

    let engine = app_source("app/services/prompt_execution.rs");
    assert!(
        engine.contains("struct PromptExecutionEngine"),
        "PromptExecutionEngine source must exist"
    );
    assert!(
        engine.contains("pub sessions: Arc<dyn SessionRuntimeReader>")
            && engine.contains("pub turns: Arc<dyn ModelTurnGateway>")
            && engine.contains("pub side_effects: Arc<dyn RuntimeSideEffects>"),
        "PromptExecutionEngine deps must be bounded by session/turn/side-effect contracts"
    );
    assert!(
        !engine.contains("StorePort") && !engine.contains("zen_agent_ports"),
        "PromptExecutionEngine must not depend on external store ports"
    );
    assert!(
        !engine.contains("SessionRuntimeAppService")
            && !engine.contains("RuntimeArchitecture")
            && !engine.contains("RuntimeServices"),
        "PromptExecutionEngine must not depend on compatibility runtime containers"
    );
}

#[test]
fn runtime_side_effects_boundary_replaces_core_runtime_observers_in_core_services() {
    let turn_service = app_source("app/services/turn.rs");
    assert!(
        turn_service.contains("RuntimeSideEffects"),
        "TurnService must depend on RuntimeSideEffects"
    );
    assert!(
        !turn_service.contains("CoreRuntimeObservers"),
        "TurnService must not keep the legacy CoreRuntimeObservers boundary"
    );

    let tool_service = app_source("app/services/tool.rs");
    assert!(
        tool_service.contains("RuntimeSideEffects"),
        "ToolService must depend on RuntimeSideEffects"
    );
    assert!(
        !tool_service.contains("CoreRuntimeObservers"),
        "ToolService must not keep the legacy CoreRuntimeObservers boundary"
    );
    assert!(
        tool_service.contains("on_post_tool_use"),
        "ToolService must call staged post-tool side effects through RuntimeSideEffects"
    );
}

#[test]
fn tool_execution_outcomes_expose_task_transition_recommendations() {
    let core_types = app_source("app/core_types.rs");
    assert!(
        core_types.contains("struct TaskTransitionRecommendation"),
        "core tool runtime DTOs must define a task transition recommendation shape"
    );
    assert!(
        core_types
            .contains("pub recommended_task_transition: Option<TaskTransitionRecommendation>"),
        "registered tool execution outcome must expose a recommended task transition"
    );

    let tool_service = app_source("app/services/tool.rs");
    assert!(
        tool_service.contains("recommended_task_transition: Some(")
            && tool_service.contains("TaskTransitionRecommendation::tool_execution_finished()"),
        "ToolService must populate transition recommendations in executed outcomes"
    );
    assert!(
        !tool_service.contains(
            "transition_task_and_record_runtime_event(\n                &session.session_id,\n                waiting_task,\n                TaskLifecycleState::Executing"
        ),
        "ToolService success path must not directly apply the final executing transition"
    );
}

#[test]
fn prompt_execution_engine_owns_recommended_tool_transition_application() {
    let engine = app_source("app/services/prompt_execution.rs");
    assert!(
        engine.contains("apply_recommended_tool_transition"),
        "PromptExecutionEngine must own recommended tool transition application"
    );
    assert!(
        engine.contains("recommended_task_transition.take()"),
        "PromptExecutionEngine must consume transition recommendations exactly once"
    );
    assert!(
        engine.contains("apply_runtime_transition"),
        "PromptExecutionEngine must apply recommended transitions through TaskCommands"
    );

    let runtime = app_source("session_runtime.rs");
    assert!(
        !runtime.contains("async fn apply_recommended_tool_transition"),
        "compatibility session runtime must not keep local recommended transition application"
    );

    let composition = app_source("app/composition.rs");
    assert!(
        composition.contains(".prompt_execution")
            && composition.contains(".apply_recommended_tool_transition(session_id, outcome)"),
        "RuntimeArchitecture must route recommended transition application through PromptExecutionEngine"
    );
}

#[test]
fn runtime_architecture_routes_tool_execution_through_prompt_execution_engine() {
    let engine = app_source("app/services/prompt_execution.rs");
    assert!(
        engine.contains("execute_tool_call")
            && engine.contains("execute_approved_tool_call")
            && engine.contains(".tools.execute(")
            && engine.contains(".tools.execute_approved("),
        "PromptExecutionEngine must expose tool execution entrypoints over ToolRuntime"
    );

    let composition = app_source("app/composition.rs");
    assert!(
        composition.contains(".prompt_execution")
            && composition.contains(".execute_tool_call(input)")
            && composition.contains(".prompt_execution")
            && composition.contains(".execute_approved_tool_call(input)"),
        "RuntimeArchitecture tool execution methods must route through PromptExecutionEngine"
    );
    assert!(
        !composition.contains("ToolService as crate::app::contracts::ToolRuntime>::execute")
            && !composition
                .contains("ToolService as crate::app::contracts::ToolRuntime>::execute_approved"),
        "RuntimeArchitecture must not bypass PromptExecutionEngine for tool execution"
    );
}

#[test]
fn coordinator_submit_flow_is_routed_through_prompt_execution_engine() {
    let coordinator = app_source("app/coordinator.rs");
    assert!(
        coordinator.contains("pub(crate) async fn submit_prompt("),
        "RuntimeCoordinator must expose the default submit entrypoint"
    );
    assert!(
        coordinator.contains("pub(crate) async fn submit_prompt_with_skills("),
        "RuntimeCoordinator must expose the skill-aware submit entrypoint"
    );
    assert!(
        coordinator.contains(".prompt_execution")
            && coordinator.contains(".execute_submit(")
            && coordinator.contains(".execute_submit_with_skills("),
        "RuntimeCoordinator submit methods must delegate to PromptExecutionEngine"
    );

    let engine = app_source("app/services/prompt_execution.rs");
    assert!(
        engine.contains("pub(crate) async fn execute_submit("),
        "PromptExecutionEngine must expose the default submit executor"
    );
    assert!(
        engine.contains("pub(crate) async fn execute_submit_with_skills("),
        "PromptExecutionEngine must expose the skill-aware submit executor"
    );

    let composition = app_source("app/composition.rs");
    assert!(
        composition.contains("self.coordinator")
            && composition.contains(".submit_prompt(executor, session_id, prompt_text)")
            && composition.contains(
                ".submit_prompt_with_skills(executor, session_id, prompt_text, skill_names)"
            ),
        "RuntimeArchitecture must route public submit calls through RuntimeCoordinator"
    );

    let runtime = app_source("session_runtime.rs");
    let public_submit_body = runtime
        .split("pub async fn submit_prompt(")
        .nth(1)
        .and_then(|tail| tail.split("pub async fn submit_prompt_with_skills").next())
        .expect("public submit prompt body");
    assert!(
        public_submit_body.contains("self.runtime_architecture")
            && public_submit_body.contains(".submit_prompt(self, session_id, prompt_text)"),
        "SessionRuntimeAppService::submit_prompt must forward through RuntimeArchitecture"
    );
    let public_submit_with_skills_body = runtime
        .split("pub async fn submit_prompt_with_skills(")
        .nth(1)
        .and_then(|tail| tail.split("pub async fn submit_gateway_prompt").next())
        .expect("public skill-aware submit body");
    assert!(
        public_submit_with_skills_body.contains("self.runtime_architecture")
            && public_submit_with_skills_body
                .contains(".submit_prompt_with_skills(self, session_id, prompt_text, skill_names)"),
        "SessionRuntimeAppService::submit_prompt_with_skills must forward through RuntimeArchitecture"
    );
}

#[test]
fn prompt_execution_engine_owns_submit_session_preparation() {
    let engine = app_source("app/services/prompt_execution.rs");
    assert!(
        engine.contains(".sessions.get_session(&session_id)")
            && engine.contains("SessionLifecycleState::Interrupted"),
        "PromptExecutionEngine must own submit session lookup and interruption checks"
    );
    assert!(
        engine.contains(".resolve_submit_skill_attachments(&session, &skill_names)")
            && engine.contains(".execute_prepared_task_submit(")
            && engine.contains("PreparedPromptSubmit {"),
        "PromptExecutionEngine must orchestrate skill resolution before prepared submit execution"
    );

    let contracts = app_source("app/contracts.rs");
    assert!(
        contracts.contains("resolve_submit_skill_attachments")
            && contracts.contains("load_submit_prompt_context")
            && contracts.contains("execute_prepared_task_submit"),
        "PromptSubmitExecutor must expose prepared-submit hooks instead of owning session preparation"
    );

    let runtime = app_source("session_runtime.rs");
    assert!(
        !runtime.contains("async fn legacy_execute_submit_with_skills"),
        "legacy skill-aware submit hook must be deleted after engine owns session preparation"
    );
    let prepared_body = runtime
        .split("async fn execute_model_prompt_remainder")
        .nth(1)
        .and_then(|tail| tail.split("async fn build_prompt_context_snapshot").next())
        .expect("model prompt remainder");
    assert!(
        !prepared_body.contains("session_store.get_session")
            && !prepared_body.contains("SessionLifecycleState::Interrupted"),
        "prepared submit compatibility hook must not own session preparation"
    );
}

#[test]
fn prompt_execution_engine_owns_public_prepared_submit_orchestration() {
    let engine = app_source("app/services/prompt_execution.rs");
    assert!(
        engine.contains("load_submit_prompt_context(&session)")
            && engine.contains(".tasks")
            && engine.contains(".create_prompt_task(&session, prompt_text.clone())"),
        "PromptExecutionEngine must load submit context before creating the public prompt task"
    );
    assert!(
        engine.contains("RuntimeEventKind::UserPromptSubmitted")
            && engine.contains("RuntimeEventKind::SkillContextSkipped")
            && engine.contains("RuntimeEventKind::SkillContextAttached"),
        "PromptExecutionEngine must own public submit and skill runtime-event orchestration"
    );
    assert!(
        engine.contains(".execute_prepared_task_submit("),
        "PromptExecutionEngine must delegate only the remaining prepared task execution"
    );

    let contracts = app_source("app/contracts.rs");
    assert!(
        contracts.contains("load_submit_prompt_context")
            && contracts.contains("execute_prepared_task_submit")
            && contracts.contains("PreparedPromptSubmit"),
        "PromptSubmitExecutor must expose context-load and prepared-task continuation hooks"
    );

    let runtime = app_source("session_runtime.rs");
    assert!(
        !runtime.contains("async fn legacy_execute_prepared_submit"),
        "runtime must not keep the old broad prepared-submit compatibility hook"
    );
}

#[test]
fn prompt_execution_engine_owns_prepared_submit_branch_selection() {
    let engine = app_source("app/services/prompt_execution.rs");
    assert!(
        engine.contains("resolve_prepared_submit_branch")
            && engine.contains("match branch")
            && engine.contains("PreparedTaskSubmitBranch::Background")
            && engine.contains("PreparedTaskSubmitBranch::Tool")
            && engine.contains("PreparedTaskSubmitBranch::Approval")
            && engine.contains("PreparedTaskSubmitBranch::Model"),
        "PromptExecutionEngine must own prepared submit branch selection"
    );

    let runtime = app_source("session_runtime.rs");
    let remainder = runtime
        .split("async fn execute_model_prompt_remainder")
        .nth(1)
        .and_then(|tail| tail.split("async fn build_prompt_context_snapshot").next())
        .expect("model prompt remainder");
    for parser in [
        "parse_background_echo_prompt",
        "parse_background_unsupported_prompt",
        "parse_tool_prompt",
        "parse_approval_prompt",
    ] {
        assert!(
            !remainder.contains(parser),
            "runtime prepared submit remainder must not own branch parser: {parser}"
        );
    }
}

#[test]
fn prompt_execution_engine_owns_model_prompt_orchestration() {
    let engine = app_source("app/services/prompt_execution.rs");
    assert!(
        engine.contains("prepare_model_prompt")
            && engine.contains("emit_model_context_signal")
            && engine.contains("append_inline_execution_started")
            && engine.contains("execute_model_turn_loop"),
        "PromptExecutionEngine must own model prompt context/signal/task-state orchestration"
    );

    let contracts = app_source("app/contracts.rs");
    assert!(
        contracts.contains("prepare_model_prompt")
            && contracts.contains("emit_model_context_signal")
            && contracts.contains("append_inline_execution_started")
            && contracts.contains("execute_model_turn_loop"),
        "PromptSubmitExecutor must expose narrow model prompt hooks"
    );

    let runtime = app_source("session_runtime.rs");
    let model_remainder = runtime
        .split("async fn execute_model_prompt_remainder")
        .nth(1)
        .and_then(|tail| tail.split("async fn prepare_legacy_inline_submit").next())
        .expect("model prompt remainder");
    for forbidden in [
        "build_prompt_context_snapshot_from_loaded_context",
        "emit_context_signal(",
        "append_task_state_changed_event(",
    ] {
        assert!(
            !model_remainder.contains(forbidden),
            "runtime model remainder must not own model orchestration step: {forbidden}"
        );
    }
}

#[test]
fn prompt_execution_engine_owns_model_turn_loop_entrypoint() {
    let engine = app_source("app/services/prompt_execution.rs");
    assert!(
        engine.contains("async fn execute_model_turn_loop")
            && engine.contains("self.execute_model_turn_loop("),
        "PromptExecutionEngine must expose and call the model turn loop entrypoint"
    );

    let contracts = app_source("app/contracts.rs");
    assert!(
        contracts.contains("execute_model_turn_loop"),
        "PromptSubmitExecutor must expose the model loop as a compatibility hook"
    );

    let runtime = app_source("session_runtime.rs");
    assert!(
        !runtime
            .contains("async fn execute_model_turn_loop(\r\n        &self,\r\n        session:")
            && !runtime
                .contains("async fn execute_model_turn_loop(\n        &self,\n        session:"),
        "SessionRuntimeAppService must not own the target-named model loop entrypoint"
    );
    assert!(
        runtime.contains("async fn legacy_execute_model_turn_loop("),
        "remaining runtime model loop implementation must be explicitly legacy-named"
    );
}

#[test]
fn prompt_execution_engine_owns_model_call_start_and_tool_visibility_gate() {
    let engine = app_source("app/services/prompt_execution.rs");
    assert!(
        engine.contains("prepare_model_call_start")
            && engine.contains("RuntimeEventKind::ModelCallStarted")
            && engine.contains(".tools")
            && engine.contains(".visible_tools(")
            && engine.contains("would_be_visible_without_model_capability_count")
            && engine.contains("handle_unsupported_model_tools"),
        "PromptExecutionEngine must own model call start, visible tools, and unsupported tool capability gate"
    );

    let contracts = app_source("app/contracts.rs");
    assert!(
        contracts.contains("prepare_model_call_start")
            && contracts.contains("execute_model_completion")
            && contracts.contains("handle_unsupported_model_tools"),
        "PromptSubmitExecutor must expose narrow model-call hooks"
    );

    let runtime = app_source("session_runtime.rs");
    let legacy_loop = runtime
        .split("async fn legacy_execute_model_turn_loop_common")
        .nth(1)
        .and_then(|tail| {
            tail.split("async fn prepare_legacy_model_call_start")
                .next()
        })
        .expect("legacy model loop common body");
    for forbidden in [
        "resolve_visible_tools_for_prompt_mode",
        "would_be_visible_without_model_capability_count",
        "unsupported_capability",
    ] {
        assert!(
            !legacy_loop.contains(forbidden),
            "legacy model loop must not own model-call start gate: {forbidden}"
        );
    }
}

#[test]
fn legacy_model_turn_loop_delegates_completion_request_and_provider_recovery() {
    let runtime = app_source("session_runtime.rs");
    let legacy_loop = runtime
        .split("async fn legacy_execute_model_turn_loop_common")
        .nth(1)
        .and_then(|tail| {
            tail.split("async fn prepare_legacy_model_call_start")
                .next()
        })
        .expect("legacy model loop common body");

    assert!(
        legacy_loop.contains("execute_model_completion_with_reactive_retry"),
        "legacy model loop should delegate model completion request/recovery to a narrow helper"
    );
    for forbidden in [
        "execute_chat_model_request(",
        "normalize_provider_error",
        "RuntimeEventKind::ProviderErrorClassified",
        "RuntimeEventKind::ReactiveRetryAttemptRecorded",
        "get_latest_compaction_checkpoint",
        "prepare_reactive_retry_compaction",
    ] {
        assert!(
            !legacy_loop.contains(forbidden),
            "legacy model loop common must not inline completion recovery detail: {forbidden}"
        );
    }
}

#[test]
fn prompt_execution_engine_owns_initial_model_completion_attempt_orchestration() {
    let engine = app_source("app/services/prompt_execution.rs");
    assert!(
        engine.contains("execute_model_completion_with_reactive_retry")
            && engine.contains("continue_model_completion_after_attempt")
            && engine.contains("PreparedModelCompletionAttempt")
            && engine.contains("PreparedModelCompletionContinuation"),
        "PromptExecutionEngine must orchestrate the initial model completion attempt before runtime continuation"
    );

    let contracts = app_source("app/contracts.rs");
    assert!(
        contracts.contains("execute_model_completion_with_reactive_retry")
            && contracts.contains("continue_model_completion_after_attempt"),
        "PromptSubmitExecutor must expose narrow attempt and continuation hooks"
    );

    let runtime = app_source("session_runtime.rs");
    let compatibility_completion = runtime
        .split("async fn execute_model_completion(")
        .nth(1)
        .and_then(|tail| {
            tail.split("async fn execute_model_completion_with_reactive_retry")
                .next()
        })
        .expect("compatibility execute_model_completion body");
    assert!(
        compatibility_completion.contains("execute_model_completion_with_reactive_retry")
            && compatibility_completion.contains("continue_model_completion_after_attempt"),
        "runtime compatibility completion hook should compose narrow attempt and continuation hooks"
    );
    assert!(
        !compatibility_completion.contains("legacy_execute_model_turn_loop_common"),
        "runtime compatibility completion hook must not call the legacy loop directly"
    );
}

#[test]
fn legacy_model_turn_loop_delegates_final_assistant_completion_branch() {
    let runtime = app_source("session_runtime.rs");
    let final_branch = runtime
        .split("ChatCompletionOutcome::FinalAssistantMessage")
        .nth(1)
        .and_then(|tail| tail.split("ChatCompletionOutcome::ToolCalls").next())
        .expect("final assistant outcome branch");

    assert!(
        final_branch.contains("complete_final_assistant_model_turn"),
        "legacy model loop should delegate final assistant completion to a narrow helper"
    );
    for forbidden in [
        "persist_assistant_turn_and_complete_task",
        "SubmitPromptResult {",
        "assistant reply persisted",
        "approval_request_id: None",
    ] {
        assert!(
            !final_branch.contains(forbidden),
            "legacy final assistant branch must not inline submit-result completion detail: {forbidden}"
        );
    }

    let helper_body = runtime
        .split("async fn complete_final_assistant_model_turn")
        .nth(1)
        .and_then(|tail| {
            tail.split("async fn prepare_legacy_model_call_start")
                .next()
        })
        .expect("final assistant completion helper body");
    assert!(
        helper_body.contains("persist_assistant_turn_and_complete_task")
            && helper_body.contains("SubmitPromptResult {"),
        "final assistant completion helper must own assistant persistence and submit result assembly"
    );
}

#[test]
fn legacy_model_turn_loop_delegates_tool_calls_completion_branch() {
    let runtime = app_source("session_runtime.rs");
    let services_mod = app_source("app/services/mod.rs");
    let model_tool_call_service = app_source("app/services/model_tool_call.rs");

    assert!(
        services_mod.contains("pub(crate) mod model_tool_call;"),
        "app services module should expose model tool-call orchestration service"
    );
    assert!(
        model_tool_call_service.contains("pub(crate) struct ModelToolCallOutcomeOrchestrator")
            && model_tool_call_service.contains("pub(crate) enum ModelToolCallsFailFastDecision")
            && model_tool_call_service.contains("pub(crate) struct ModelToolCallsOutcomeInput")
            && model_tool_call_service.contains("pub(crate) struct ModelToolCallsExecutionInput")
            && model_tool_call_service.contains("pub(crate) trait ModelToolCallRuntimePort")
            && model_tool_call_service.contains("pub(crate) struct ModelToolCallOutcomeService"),
        "model tool-call outcome seam should live outside session_runtime"
    );
    assert!(
        !runtime.contains("struct ModelToolCallOutcomeOrchestrator")
            && !runtime.contains("enum ModelToolCallsFailFastDecision"),
        "session_runtime must not define model tool-call orchestration seam types"
    );

    let tool_calls_branch = runtime
        .split("ChatCompletionOutcome::ToolCalls { tool_calls } =>")
        .nth(1)
        .and_then(|tail| tail.split("async fn complete_final_assistant_model_turn").next())
        .expect("tool calls outcome branch");

    assert!(
        tool_calls_branch.contains("handle_model_tool_calls_outcome"),
        "legacy model loop should delegate tool calls outcome handling to a narrow helper"
    );
    assert!(
        tool_calls_branch.contains("ModelToolCallsOutcomeInput {"),
        "legacy model loop should aggregate owned tool-call outcome inputs into a DTO"
    );
    for forbidden in [
        "PromptExecutionMode::DraftOnlyNoTools",
        "RuntimeEventKind::ModelCallCompleted",
        "model returned empty tool call list",
        "execute_model_requested_tool_call",
        "ApprovalRequired",
    ] {
        assert!(
            !tool_calls_branch.contains(forbidden),
            "legacy tool calls branch must not inline tool-call completion detail: {forbidden}"
        );
    }

    let helper_body = runtime
        .split("async fn handle_model_tool_calls_outcome")
        .nth(1)
        .and_then(|tail| {
            tail.split("async fn execute_model_completion_with_reactive_retry")
                .next()
        })
        .expect("tool calls outcome helper body");
    assert!(
        helper_body.contains("ModelToolCallOutcomeService::handle_model_tool_calls_outcome"),
        "runtime tool calls outcome helper should delegate orchestration to the model tool-call service"
    );
    for forbidden in [
        "PromptExecutionMode::DraftOnlyNoTools",
        "model returned empty tool call list",
        "execute_model_requested_tool_call",
        "ApprovalRequired",
        "fail_fast_model_tool_calls_outcome",
        "execute_model_tool_calls_until_blocked",
        "ModelToolCallsExecutionInput {",
    ] {
        assert!(
            !helper_body.contains(forbidden),
            "tool calls outcome helper must not inline delegated tool-call detail: {forbidden}"
        );
    }

    let service_body = model_tool_call_service
        .split("impl ModelToolCallOutcomeService")
        .nth(1)
        .and_then(|tail| tail.split("impl ModelToolCallOutcomeOrchestrator").next())
        .expect("model tool-call outcome service body");
    for required in [
        "handle_model_tool_calls_outcome",
        "fail_fast_model_tool_calls_outcome",
        "execute_model_tool_calls_until_blocked",
        "ModelToolCallsExecutionInput {",
        "ModelMessage::assistant_tool_calls",
        "execute_model_requested_tool_call",
        "ModelToolCallOutcomeOrchestrator::apply_executed_model_tool_call_outcome",
        "ModelToolCallOutcomeOrchestrator::complete_waiting_approval",
    ] {
        assert!(
            service_body.contains(required),
            "model tool-call outcome service must own tool-call orchestration detail: {required}"
        );
    }
    for forbidden in [
        "SubmitPromptResult {",
        "ApprovalRequired",
        "approval_request_id: Some",
        "WAITING_APPROVAL",
        "outcome.next_sequence_no",
        "outcome.task",
        "outcome.tool_result_message",
    ] {
        assert!(
            !service_body.contains(forbidden),
            "model tool-call outcome service must not inline pure result detail: {forbidden}"
        );
    }

    let orchestrator_body = model_tool_call_service
        .split("impl ModelToolCallOutcomeOrchestrator")
        .nth(1)
        .expect("model tool-call outcome orchestrator body");
    for required in [
        "fn apply_executed_model_tool_call_outcome",
        "outcome.next_sequence_no",
        "outcome.task",
        "outcome.tool_result_message",
        "fn complete_waiting_approval",
        "SubmitPromptResult {",
        "ApprovalRequired",
        "approval_request_id: Some",
        "WAITING_APPROVAL",
        "fn evaluate_tool_calls_fail_fast",
        "PromptExecutionMode::DraftOnlyNoTools",
        "tool_calls.is_empty()",
        "ModelToolCallsFailFastDecision::FailTask",
    ] {
        assert!(
            orchestrator_body.contains(required),
            "model tool-call outcome orchestrator must own result mapping detail: {required}"
        );
    }
    assert!(
        model_tool_call_service.contains("pub(crate) enum ModelToolCallsFailFastDecision"),
        "model tool-call fail-fast decisions should be represented as a narrow DTO"
    );

    let port_impl_body = runtime
        .split("impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U> ModelToolCallRuntimePort")
        .nth(1)
        .expect("model tool-call runtime port impl body");
    for required in [
        "RuntimeEventKind::ModelCallCompleted",
        "PromptExecutionWorkflow::model_call_completed_payload",
        "execute_model_requested_tool_call",
        "transition_task",
    ] {
        assert!(
            port_impl_body.contains(required),
            "runtime port adapter must own runtime side effect detail: {required}"
        );
    }
    for forbidden in [
        "prompt_mode == PromptExecutionMode::DraftOnlyNoTools",
        "tool_calls.is_empty()",
        "model returned empty tool call list",
    ] {
        assert!(
            !port_impl_body.contains(forbidden),
            "tool calls fail-fast helper must not inline pure validation detail: {forbidden}"
        );
    }
}

#[test]
fn tool_runtime_failures_use_typed_outcomes_not_transition_errors() {
    let core_types = app_source("app/core_types.rs");
    assert!(
        !core_types.contains("ToolRuntimeTransitionError"),
        "tool runtime failures must not use an error downcast bridge"
    );
    assert!(
        core_types.contains("ToolCallExecutionOutcome")
            && core_types.contains("Failed(ToolCallFailureOutcome)"),
        "ToolCallExecutionOutcome must expose typed failure outcomes"
    );

    let engine = app_source("app/services/prompt_execution.rs");
    assert!(
        !engine.contains("downcast_ref::<ToolRuntimeTransitionError>")
            && !engine.contains("apply_tool_runtime_error"),
        "PromptExecutionEngine must not recover transition intents from error downcasts"
    );

    let tool_service = app_source("app/services/tool.rs");
    assert!(
        !tool_service.contains("runtime_transition_error")
            && !tool_service.contains("ToolRuntimeTransitionError"),
        "ToolService must return typed failure outcomes instead of transition errors"
    );
}

#[test]
fn tool_service_no_longer_depends_on_broad_task_runtime_contract() {
    let tool_service = app_source("app/services/tool.rs");
    assert!(
        !tool_service.contains("TaskRuntime"),
        "ToolService must not depend on the broad TaskRuntime contract"
    );
    assert!(
        !tool_service.contains("TaskCommands") && tool_service.contains("ApprovalCommands"),
        "ToolService must not depend on task command contracts; task transitions are engine-owned"
    );
    assert!(
        !tool_service.contains("pub task_commands: Arc<dyn TaskCommands>")
            && tool_service.contains("pub approvals: Arc<dyn ApprovalCommands>"),
        "ToolServiceDeps must keep approval commands but not task transition commands"
    );
    assert!(
        !tool_service.contains("TaskTransitionInput")
            && !tool_service.contains("TaskStateChangedPayload")
            && !tool_service.contains(".transition("),
        "ToolService must not directly construct task transition inputs or call transition itself"
    );
    assert!(
        !tool_service.contains("async fn transition_task(")
            && !tool_service.contains("async fn transition_task_and_record_runtime_event(")
            && !tool_service.contains("transition_task(")
            && !tool_service.contains("transition_task_and_record_runtime_event("),
        "ToolService must not keep local task transition orchestration helpers"
    );
    assert!(
        !tool_service.contains("TaskLifecycleState::WaitingTool")
            && !tool_service.contains("TaskLifecycleState::Failed")
            && !tool_service.contains("TaskLifecycleState::Executing"),
        "ToolService must not decide task lifecycle transitions; the engine/runtime boundary must own them"
    );
}

#[test]
fn approval_response_resolution_is_owned_by_task_service() {
    let task_service = app_source("app/services/task.rs");
    assert!(
        task_service.contains("resolve_approval_response"),
        "approval response resolution must be implemented in TaskService"
    );
    assert!(
        task_service.contains("ApprovalResponseResolution"),
        "TaskService must return a narrow approval response resolution DTO"
    );

    let runtime = app_source("session_runtime.rs");
    assert!(
        runtime.contains("resolve_approval_response"),
        "compatibility runtime must use TaskService for approval response state changes"
    );
}

#[test]
fn approval_response_completion_without_tool_continuation_is_owned_by_task_service() {
    let task_service = app_source("app/services/task.rs");
    assert!(
        task_service.contains("complete_resolved_approval_without_tool_continuation"),
        "TaskService must complete approval responses that do not continue tool execution"
    );
    assert!(
        task_service.contains("stub-approval-approved"),
        "TaskService must own approved non-tool approval assistant completion"
    );
    assert!(
        task_service.contains("stub-approval-denied"),
        "TaskService must own denied approval assistant completion"
    );

    let runtime = app_source("session_runtime.rs");
    assert!(
        !runtime.contains("stub-approval-approved"),
        "compatibility runtime must not own approved non-tool approval completion"
    );
    assert!(
        !runtime.contains("stub-approval-denied"),
        "compatibility runtime must not own denied approval completion"
    );
}

#[test]
fn approved_tool_continuation_task_preparation_is_owned_by_task_service() {
    let task_service = app_source("app/services/task.rs");
    assert!(
        task_service.contains("prepare_approved_tool_continuation"),
        "TaskService must prepare approved tool continuation task transitions"
    );
    assert!(
        task_service.contains("ApprovedToolContinuationPreparation"),
        "TaskService must return a narrow approved tool continuation preparation DTO"
    );

    let runtime = app_source("session_runtime.rs");
    assert!(
        !runtime.contains("\"approval granted\""),
        "compatibility runtime must not own approved tool continuation planned transition"
    );
    assert!(
        !runtime.contains("\"resuming after approval\""),
        "compatibility runtime must not own approved tool continuation executing transition"
    );
}

#[test]
fn task_app_service_routes_migrated_methods_through_runtime_architecture() {
    let source = app_source("task/service.rs");
    for forbidden in [
        "self.runtime.get_task(",
        "self.runtime.list_tasks(",
        "self.runtime.list_session_tasks(",
        "self.runtime.list_task_events(",
        "self.runtime.list_task_events_after(",
        "self.runtime.list_task_tool_calls(",
        "self.runtime.get_background_job(",
        "self.runtime.list_task_background_jobs(",
        "self.runtime.run_due_background_jobs_once(",
        "self.runtime.get_approval_request(",
        "self.runtime.remember_approval_decision_for_test(",
        "self.runtime.list_remembered_approvals(",
        "self.runtime.revoke_remembered_approval(",
        "self.runtime.cancel_task(",
        "self.runtime.task_store_ref()",
    ] {
        assert!(
            !source.contains(forbidden),
            "TaskAppService migrated method still calls compatibility runtime: {forbidden}"
        );
    }
    assert!(
        source.contains("architecture: &'a RuntimeArchitecture"),
        "TaskAppService must hold the runtime architecture for migrated methods"
    );
    assert!(
        source.contains("task_store: &'a T"),
        "TaskAppService must hold the narrow task store reference for graph methods"
    );
    assert!(
        source.contains("trait ApprovedToolContinuationRunner"),
        "TaskAppService must use a narrowly named approved tool continuation bridge"
    );
    assert!(
        source
            .contains("approved_tool_continuation_runner: &'a dyn ApprovedToolContinuationRunner"),
        "TaskAppService must name the remaining approval bridge by its actual continuation role"
    );
    assert!(
        !source.contains("TaskApprovalResponder"),
        "TaskAppService must not retain broad approval responder naming"
    );
    assert!(
        !source.contains("approval_responder"),
        "TaskAppService must not retain broad approval responder field naming"
    );
    assert!(
        !source.contains("runtime: &'a SessionRuntimeAppService"),
        "TaskAppService must not store the concrete compatibility runtime"
    );
}

#[test]
fn task_diagnostics_are_routed_through_runtime_architecture() {
    let task_facade = app_source("task/service.rs");
    assert!(
        task_facade.contains("self.architecture")
            && task_facade.contains(".inspect_task(task_id, after_sequence_no, limit)"),
        "TaskAppService::inspect_task must route through RuntimeArchitecture"
    );
    assert!(
        !task_facade.contains("trait TaskDiagnosticsReader"),
        "TaskAppService must not keep a diagnostics compatibility bridge"
    );
    assert!(
        !task_facade.contains("diagnostics_reader: &'a dyn TaskDiagnosticsReader"),
        "TaskAppService must not store a diagnostics compatibility bridge"
    );

    let composition = app_source("app/composition.rs");
    assert!(
        composition.contains("pub(crate) async fn inspect_task("),
        "RuntimeArchitecture must own task diagnostics composition"
    );
}

#[test]
fn task_approval_bridge_only_exposes_with_options_execution() {
    let source = app_source("task/service.rs");
    let trait_start = source
        .find("pub(crate) trait ApprovedToolContinuationRunner")
        .expect("ApprovedToolContinuationRunner trait should exist");
    let trait_end = source[trait_start..]
        .find("pub(crate) trait TaskTerminalObserver")
        .expect("ApprovedToolContinuationRunner trait should precede TaskTerminalObserver");
    let approval_bridge_trait = &source[trait_start..trait_start + trait_end];

    assert!(
        !approval_bridge_trait.contains("fn respond_approval("),
        "TaskApprovalResponder must not bridge the default approval response helper"
    );
    assert!(
        source.contains("RespondApprovalOptions::default()"),
        "TaskAppService::respond_approval must delegate to with-options using default options"
    );
    assert!(
        !approval_bridge_trait.contains("fn respond_approval_with_options("),
        "TaskApprovalResponder must not bridge the full with-options approval API"
    );
}

#[test]
fn task_approval_with_options_is_orchestrated_before_continuation_bridge() {
    let source = app_source("task/service.rs");
    let trait_start = source
        .find("pub(crate) trait ApprovedToolContinuationRunner")
        .expect("ApprovedToolContinuationRunner trait should exist");
    let trait_end = source[trait_start..]
        .find("pub(crate) trait TaskTerminalObserver")
        .expect("ApprovedToolContinuationRunner trait should precede TaskTerminalObserver");
    let approval_bridge_trait = &source[trait_start..trait_start + trait_end];

    assert!(
        !approval_bridge_trait.contains("respond_approval_with_options"),
        "ApprovedToolContinuationRunner must not bridge the full approval response API"
    );
    assert!(
        approval_bridge_trait.contains("continue_approved_tool_response"),
        "ApprovedToolContinuationRunner should only bridge approved tool continuation execution"
    );
    assert!(
        !approval_bridge_trait.contains("observe_terminal_approval_task"),
        "ApprovedToolContinuationRunner must not own terminal side-effect observation"
    );
    assert!(
        source.contains("trait TaskTerminalObserver"),
        "TaskAppService should isolate terminal side effects behind a separate observer bridge"
    );
    assert!(
        source.contains("terminal_observer: &'a dyn TaskTerminalObserver"),
        "TaskAppService should not route terminal side effects through the approval responder"
    );
    assert!(
        source.contains(".resolve_approval_response("),
        "TaskAppService::respond_approval_with_options must own approval response resolution"
    );
    assert!(
        source.contains(".complete_resolved_approval_without_tool_continuation("),
        "TaskAppService::respond_approval_with_options must complete non-tool approval responses through RuntimeArchitecture"
    );
}

#[test]
fn remaining_session_runtime_task_bridges_are_marked_legacy() {
    let task_source = app_source("task/service.rs");
    let runtime_source = app_source("session_runtime.rs");

    assert!(
        task_source.contains("legacy_continue_approved_tool_response"),
        "approved tool continuation bridge must call a legacy-named compatibility runtime helper"
    );
    assert!(
        task_source.contains("legacy_observe_terminal_approval_task"),
        "terminal observer bridge must call a legacy-named compatibility runtime helper"
    );
    assert!(
        runtime_source.contains("pub(crate) async fn legacy_continue_approved_tool_response"),
        "compatibility runtime approved-tool continuation helper must be explicitly legacy-named"
    );
    assert!(
        runtime_source.contains("pub(crate) async fn legacy_observe_terminal_approval_task"),
        "compatibility runtime terminal observer helper must be explicitly legacy-named"
    );
    assert!(
        !runtime_source.contains("pub(crate) async fn continue_approved_tool_response"),
        "compatibility runtime must not expose target-style approved continuation naming"
    );
    assert!(
        !runtime_source.contains("pub(crate) async fn observe_terminal_approval_task"),
        "compatibility runtime must not expose target-style terminal observer naming"
    );
}

#[test]
fn task8_remaining_legacy_bridges_are_explicitly_task9_task10_blocked() {
    let runtime_source = app_source("session_runtime.rs");
    let continuation_start = runtime_source
        .find("pub(crate) async fn legacy_continue_approved_tool_response")
        .expect("legacy approved continuation bridge should remain explicit");
    let terminal_start = runtime_source
        .find("pub(crate) async fn legacy_observe_terminal_approval_task")
        .expect("legacy terminal observer bridge should remain explicit");
    let continuation_body = &runtime_source[continuation_start..terminal_start];
    assert!(
        continuation_body.contains("Task 9/10 blocked"),
        "legacy approved continuation bridge must carry an explicit Task 9/10 blocked marker"
    );

    for task9_or_task10_dependency in [
        "load_or_rebuild_session_prompt_context",
        "build_replay_events_with_compacted_tool_outputs",
        "emit_context_signal",
        "execute_model_turn_loop",
        "persist_assistant_turn_and_complete_task",
    ] {
        assert!(
            continuation_body.contains(task9_or_task10_dependency),
            "legacy approved continuation bridge must document its Task 9/10 dependency: {task9_or_task10_dependency}"
        );
    }
    assert!(
        runtime_source.contains("Task 9/10 blocked: terminal observer side effects")
            && runtime_source.contains("project_terminal_experience_for_task"),
        "legacy terminal observer bridge depends on observer side effects that Task 9/10 must route through CoreRuntimeObservers"
    );
}

#[test]
fn core_runtime_dtos_do_not_reference_store_ports_or_runtime_container() {
    let source = app_source("app/core_types.rs");
    assert!(!source.contains("StorePort"));
    assert!(!source.contains("SessionRuntimeAppService"));
    assert!(!source.contains("RuntimeDependencyHandles"));
}

#[ignore = "enabled after M2 coordinator switch removes legacy core method bodies"]
#[test]
fn legacy_core_runtime_method_bodies_are_removed_after_m2() {
    let source = app_source("session_runtime.rs");
    for needle in [
        "async fn submit_prompt_for_session",
        "async fn execute_model_turn_loop",
        "async fn execute_registered_tool_request",
        "async fn transition_task",
        "async fn register_background_prompt",
        "async fn execute_background_job",
    ] {
        assert!(
            !source.contains(needle),
            "legacy runtime method body remains: {needle}"
        );
    }
}

#[tokio::test]
async fn runtime_service_dependency_counts_match_m1_design() -> anyhow::Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;
    let snapshot = service.runtime_architecture_snapshot_for_test();

    assert_eq!(
        snapshot.dependency_counts,
        vec![
            ("session".to_owned(), 3),
            ("turn".to_owned(), 9),
            ("task".to_owned(), 7),
            ("tool".to_owned(), 14),
            ("prompt_execution".to_owned(), 8),
            ("memory".to_owned(), 2),
            ("prompt_context".to_owned(), 4),
            ("learning".to_owned(), 5),
            ("channel".to_owned(), 2),
            ("stewardship".to_owned(), 1),
            ("autonomy".to_owned(), 1),
        ]
    );
    Ok(())
}

#[test]
fn runtime_services_store_shareable_arc_handles() {
    let source = app_source("app/composition.rs");
    for handle in [
        "pub session: Arc<SessionService>",
        "pub turn: Arc<TurnService>",
        "pub task: Arc<TaskService>",
        "pub tool: Arc<ToolService>",
        "pub prompt_execution: Arc<PromptExecutionEngine>",
    ] {
        assert!(source.contains(handle), "missing shared handle: {handle}");
    }
}
use std::{fs, path::PathBuf};

fn app_source(relative: &str) -> String {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    fs::read_to_string(root.join(relative)).expect("app source should be readable")
}
