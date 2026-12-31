use anyhow::{anyhow, Result};
use async_trait::async_trait;
use zen_agent_domain::{
    ActorContext, ContextBudgetPolicy, ModelMessage, RuntimeEventRecord, SessionId, SessionRecord,
    TaskEventRecord, TaskLifecycleState, TaskRecord,
};

use crate::{
    app::core_types::{
        ApprovalResponseResolution, ApprovedToolContinuationInput,
        ApprovedToolContinuationPreparation, PromptContextSourceData, RegisteredToolCallAppOutcome,
        RegisteredToolExecutionOutcome,
    },
    session::cancellation::TurnPhase,
    session::workflow::{
        replay::SessionPromptContext,
        submit_prompt::{
            assemble_replay_messages_with_trace_and_pressure, CompressionPromptContext,
            PromptAssemblyTrace, PromptPressureInput,
        },
    },
    task::api::ApprovalResponseResult,
};

pub(crate) struct ApprovedToolModelLoopReplayInput {
    pub session: SessionRecord,
    pub executing_task: TaskRecord,
    pub approval_source: zen_agent_domain::ApprovalSource,
}

pub(crate) struct ApprovedToolModelLoopReplay {
    pub session: SessionRecord,
    pub executing_task: TaskRecord,
    pub messages: Vec<ModelMessage>,
    pub approval_source: zen_agent_domain::ApprovalSource,
    pub context_evidence_base: Option<zen_agent_domain::ContextControlEvidenceV2>,
    pub remaining_model_steps: Option<usize>,
    pub unknown_or_invisible_reject_count: u32,
}

#[async_trait]
pub(crate) trait ApprovedToolContinuationRuntimePort: Sync {
    async fn prepare_approved_tool_continuation(
        &self,
        resolution: ApprovalResponseResolution,
    ) -> Result<ApprovedToolContinuationPreparation>;

    async fn load_approved_tool_session(
        &self,
        session_id: &SessionId,
        task: &TaskRecord,
        actor: Option<&ActorContext>,
    ) -> Result<SessionRecord>;

    async fn execute_approved_tool_call(
        &self,
        input: ApprovedToolContinuationInput,
    ) -> Result<RegisteredToolCallAppOutcome>;

    async fn compact_approved_tool_outcome_for_replay(
        &self,
        session: &SessionRecord,
        outcome: &mut RegisteredToolExecutionOutcome,
    ) -> Result<()>;

    async fn apply_approved_tool_transition(
        &self,
        session_id: &SessionId,
        outcome: &mut RegisteredToolExecutionOutcome,
    ) -> Result<()>;

    async fn list_approved_tool_task_events(
        &self,
        task: &TaskRecord,
    ) -> Result<Vec<TaskEventRecord>>;

    async fn continue_approved_tool_model_loop(
        &self,
        replay: ApprovedToolModelLoopReplay,
        next_sequence_no: i64,
        task_events: &mut Vec<TaskEventRecord>,
    ) -> Result<TaskRecord>;

    async fn complete_stub_tool_result(
        &self,
        session: SessionRecord,
        outcome: RegisteredToolExecutionOutcome,
        task_events: &mut Vec<TaskEventRecord>,
    ) -> Result<ApprovedToolContinuationTaskOutcome>;

    async fn load_approved_tool_prompt_context(
        &self,
        session: &SessionRecord,
    ) -> Result<SessionPromptContext>;

    async fn load_approved_tool_sources(
        &self,
        session: &SessionRecord,
        task: &TaskRecord,
    ) -> Result<PromptContextSourceData>;

    async fn build_approved_tool_replay_events(
        &self,
        prompt_context: &SessionPromptContext,
    ) -> Result<(
        Vec<RuntimeEventRecord>,
        crate::session::workflow::tool_history::ToolHistory,
    )>;

    fn approved_tool_context_budget_policy(&self) -> ContextBudgetPolicy;

    fn approved_tool_pressure_input(
        &self,
        session: &SessionRecord,
        replay_events: &[RuntimeEventRecord],
    ) -> PromptPressureInput;

    async fn emit_approved_tool_context_signal(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        next_sequence_no: &mut i64,
        trace: &PromptAssemblyTrace,
    ) -> Result<()>;
}

pub(crate) struct ApprovedToolContinuationService;

pub(crate) struct ApprovedToolContinuationTaskOutcome {
    pub task_id: String,
    pub task_lifecycle_state: String,
}

impl ApprovedToolContinuationService {
    pub(crate) async fn continue_after_approved_tool<R>(
        runtime: &R,
        resolution: ApprovalResponseResolution,
    ) -> Result<ApprovalResponseResult>
    where
        R: ApprovedToolContinuationRuntimePort,
    {
        let turn_context = resolution
            .turn_context
            .clone()
            .ok_or_else(|| anyhow!("turn.terminal_lost"))?;
        turn_context.checkpoint()?;
        let _continuation_phase = turn_context.enter_phase(TurnPhase::Continuation)?;
        let action = resolution.policy_tool_action.clone();
        let scoped = resolution.scoped_process_continuation.clone();
        anyhow::ensure!(
            resolution.scoped_output_request_id.is_none(),
            "approval.output.path_retired"
        );
        if action.is_none() && scoped.is_none() {
            return Err(anyhow!(
                "approved response does not require tool continuation"
            ));
        }
        if resolution.approval_state != "APPROVED" {
            return Err(anyhow!("approval response is not approved"));
        }

        let (mut outcome, completion_mode, session) = {
            let preparation = runtime
                .prepare_approved_tool_continuation(resolution.clone())
                .await?;
            let next_sequence_no = preparation.next_sequence_no;
            let session_id = resolution.session_id.clone();
            let session = runtime
                .load_approved_tool_session(&session_id, &preparation.task, turn_context.actor())
                .await?;
            turn_context.checkpoint()?;
            let tool_name = action
                .as_ref()
                .map(|action| action.tool_name.clone())
                .or_else(|| {
                    scoped.as_ref().map(|continuation| {
                        match continuation.plan().process().operation {
                            zen_agent_domain::ProcessOperationKind::FixedProgram => {
                                crate::app::fixed_program_admission::FIXED_PROGRAM_TOOL_NAME
                                    .to_owned()
                            }
                            zen_agent_domain::ProcessOperationKind::ShellReadOnly => {
                                "native.shell.run".to_owned()
                            }
                            _ => continuation.plan().tool_name().to_owned(),
                        }
                    })
                })
                .expect("validated continuation");
            let input_json = action
                .as_ref()
                .map(|action| action.input_json.clone())
                .or_else(|| {
                    scoped
                        .as_ref()
                        .map(|continuation| continuation.input_json().to_owned())
                })
                .expect("validated continuation");
            let provider_tool_call_id = action
                .as_ref()
                .and_then(|action| action.provider_tool_call_id.clone())
                .unwrap_or_else(|| resolution.tool_call_id.clone());
            let sandbox_profile_name = action
                .as_ref()
                .map(|action| action.sandbox_profile_name.clone())
                .or_else(|| {
                    scoped
                        .as_ref()
                        .map(|continuation| continuation.sandbox_profile_name().to_owned())
                })
                .expect("validated continuation");
            let estimated_tool_units = action
                .as_ref()
                .map(|action| action.estimated_tool_units)
                .or_else(|| {
                    scoped
                        .as_ref()
                        .map(|continuation| continuation.estimated_tool_units())
                })
                .expect("validated continuation");
            let completion_mode = action
                .as_ref()
                .map(|action| action.completion_mode.as_str())
                .or_else(|| {
                    scoped
                        .as_ref()
                        .map(|continuation| continuation.completion_mode())
                })
                .expect("validated continuation")
                .to_owned();
            let mcp_approval_binding_digest = action
                .as_ref()
                .and_then(|action| action.mcp_approval_binding_digest.clone());
            let mcp_grant_binding_digest = action
                .as_ref()
                .and_then(|action| action.mcp_grant_binding_digest.clone());
            let mcp_mutation_scope = action
                .as_ref()
                .and_then(|action| action.mcp_mutation_scope.clone());
            let mcp_network_scope = action
                .as_ref()
                .and_then(|action| action.mcp_network_scope.clone());
            let mcp_risk_class = action
                .as_ref()
                .and_then(|action| action.mcp_risk_class.clone());
            let mcp_grant_expires_at = action
                .as_ref()
                .and_then(|action| action.mcp_grant_expires_at.clone());
            let outcome = match runtime
                .execute_approved_tool_call(ApprovedToolContinuationInput {
                    policy_decision: action
                        .as_ref()
                        .and_then(|action| action.policy_decision.clone()),
                    web_approval_binding: action
                        .as_ref()
                        .and_then(|a| a.web_approval_binding.clone()),
                    sealed_binding: action.as_ref().and_then(|a| a.sealed_binding.clone()),
                    turn_context: turn_context.clone(),
                    approval_request_id: Some(resolution.approval_request_id.clone()),
                    session: session.clone(),
                    task: preparation.task,
                    tool_name,
                    input_json,
                    provider_tool_call_id: Some(provider_tool_call_id),
                    sandbox_profile_name,
                    estimated_tool_units,
                    sequence_start: next_sequence_no,
                    mcp_approval_binding_digest,
                    mcp_grant_binding_digest,
                    mcp_mutation_scope,
                    mcp_network_scope,
                    mcp_risk_class,
                    mcp_grant_expires_at,
                    approval_scope: Some(resolution.effective_scope),
                    scoped_process_continuation: scoped,
                })
                .await?
            {
                RegisteredToolCallAppOutcome::Executed(outcome) => outcome,
                RegisteredToolCallAppOutcome::WaitingApproval(approval) => {
                    anyhow::ensure!(
                        approval.task_id == resolution.task.task_id.0.to_string(),
                        "approval.output.task_mismatch"
                    );
                    return Ok(ApprovalResponseResult {
                        approval_request_id: resolution.approval_request_id,
                        approval_state: resolution.approval_state,
                        task_id: approval.task_id,
                        task_lifecycle_state: TaskLifecycleState::WaitingApproval
                            .as_str()
                            .to_owned(),
                        session_id: resolution.session_id.0.to_string(),
                        turn_id: resolution.task.turn_id,
                        tool_call_id: resolution.tool_call_id,
                        request_id: resolution.request_id,
                        effective_scope: resolution.effective_scope,
                    });
                }
            };
            (outcome, completion_mode, session)
        };
        let session_id = resolution.session_id.clone();
        runtime
            .compact_approved_tool_outcome_for_replay(&session, &mut outcome)
            .await?;
        runtime
            .apply_approved_tool_transition(&session_id, &mut outcome)
            .await?;
        let mut task_events = runtime
            .list_approved_tool_task_events(&outcome.task)
            .await?;

        let task = if completion_mode == "model_turn_loop" {
            turn_context.checkpoint()?;
            let mut next_sequence_no = outcome.next_sequence_no;
            // The approved tool may have run across a change in Team membership.
            let session = runtime
                .load_approved_tool_session(&session_id, &outcome.task, turn_context.actor())
                .await?;
            let replay = if let Some(mut saved) = turn_context.take_interaction_approval_replay() {
                let batch_index = saved
                    .messages
                    .iter()
                    .rposition(|message| !message.tool_calls.is_empty())
                    .ok_or_else(|| anyhow!("interaction.missing_batch"))?;
                let prior_results = saved.messages.split_off(batch_index + 1);
                let batch = saved.messages[batch_index].tool_calls.clone();
                let result = outcome.tool_result_message.content;
                saved.messages.extend(batch.into_iter().map(|call| {
                    if let Some(prior) = prior_results.iter().find(|item| {
                        item.tool_call_id.as_deref() == Some(call.tool_call_id.as_str())
                    }) {
                        return prior.clone();
                    }
                    let content = if call.tool_call_id == saved.tool_call_id {
                        result.clone()
                    } else {
                        r#"{"status":"skipped","reason_code":"approval.batch_skipped"}"#.to_owned()
                    };
                    ModelMessage::tool(&call.tool_call_id, Some(call.tool_name), content)
                }));
                ApprovedToolModelLoopReplay {
                    session,
                    executing_task: outcome.task,
                    messages: saved.messages,
                    approval_source: resolution.approval_source,
                    context_evidence_base: None,
                    remaining_model_steps: Some(saved.remaining_model_steps),
                    unknown_or_invisible_reject_count: saved.unknown_or_invisible_reject_count,
                }
            } else {
                ApprovedToolContinuationService::prepare_model_loop_replay(
                    runtime,
                    ApprovedToolModelLoopReplayInput {
                        session,
                        executing_task: outcome.task,
                        approval_source: resolution.approval_source,
                    },
                    &mut next_sequence_no,
                )
                .await?
            };
            let task = runtime
                .continue_approved_tool_model_loop(replay, next_sequence_no, &mut task_events)
                .await?;
            ApprovedToolContinuationTaskOutcome {
                task_id: task.task_id.0.to_string(),
                task_lifecycle_state: task.lifecycle_state.as_str().to_owned(),
            }
        } else {
            runtime
                .complete_stub_tool_result(session, outcome, &mut task_events)
                .await?
        };

        Ok(ApprovalResponseResult {
            approval_request_id: resolution.approval_request_id,
            approval_state: resolution.approval_state,
            task_id: task.task_id,
            task_lifecycle_state: task.task_lifecycle_state,
            session_id: resolution.session_id.0.to_string(),
            turn_id: resolution.task.turn_id,
            tool_call_id: resolution.tool_call_id,
            request_id: resolution.request_id,
            effective_scope: resolution.effective_scope,
        })
    }

    pub(crate) async fn prepare_model_loop_replay<R>(
        runtime: &R,
        input: ApprovedToolModelLoopReplayInput,
        next_sequence_no: &mut i64,
    ) -> Result<ApprovedToolModelLoopReplay>
    where
        R: ApprovedToolContinuationRuntimePort,
    {
        let ApprovedToolModelLoopReplayInput {
            session,
            executing_task,
            approval_source,
        } = input;
        let prompt_context = runtime.load_approved_tool_prompt_context(&session).await?;
        let sources = runtime
            .load_approved_tool_sources(&session, &executing_task)
            .await?;
        let (replay_events, tool_history) = runtime
            .build_approved_tool_replay_events(&prompt_context)
            .await?;
        let context_budget_policy = runtime.approved_tool_context_budget_policy();
        let pressure_input = runtime.approved_tool_pressure_input(&session, &replay_events);
        let (profile_state, profile_note) = if sources.profile_context_degraded_reason.is_some() {
            ("degraded", "fallback_without_profile")
        } else if sources.profile_facts.is_empty() {
            ("skipped", "no_profile_facts")
        } else {
            ("ok", "used")
        };
        let recovery_note = ApprovedToolContinuationOrchestrator::build_recovery_note(
            &prompt_context,
            &sources,
            profile_state,
            profile_note,
        );
        let (messages, mut trace) = assemble_replay_messages_with_trace_and_pressure(
            &session.workspace_id,
            &session.working_directory,
            &sources.tool_rule_memories,
            &sources.working_memories,
            &sources.memories,
            &sources.memory_evidence,
            &sources.profile_facts,
            &[],
            &[],
            None,
            CompressionPromptContext {
                compressed_context: prompt_context.compressed_block.as_deref(),
                checkpoint_block: prompt_context.checkpoint_block.as_deref(),
                checkpoint_layer: prompt_context.checkpoint_layer.as_deref(),
                checkpoint_source_range: prompt_context.checkpoint_source_range,
            },
            &replay_events,
            tool_history,
            prompt_context.compressed_block.is_some(),
            prompt_context.through_sequence_no,
            prompt_context.source_first_sequence_no,
            prompt_context.source_last_sequence_no,
            prompt_context.compression_reason.as_deref(),
            &context_budget_policy,
            pressure_input,
            sources.memories.len(),
            0,
            replay_events.len(),
            recovery_note,
        )?;
        trace.profile_context_state = profile_state.to_ascii_uppercase();
        trace.recall_evidence = sources.recall_evidence;
        trace.working_memory_state = sources.working_memory_state;
        trace.working_memory_selected_count = sources.working_memory_selected_count;
        trace.working_memory_rendered_chars = sources.working_memory_rendered_chars;
        trace.working_memory_note = sources.working_memory_note;
        trace.tool_rule_projection_state = sources.tool_rule_projection_state;
        trace.tool_rule_projection_count = sources.tool_rule_projection_count;
        trace.tool_rule_projection_rendered_chars = sources.tool_rule_projection_rendered_chars;
        trace.tool_rule_projection_truncated = sources.tool_rule_projection_truncated;
        trace.tool_rule_projection_note = sources.tool_rule_projection_note;
        let context_evidence_source =
            crate::session::context_evidence::source_from_prompt_trace(&trace);
        let context_evidence_base =
            crate::session::context_evidence::build_context_evidence(&context_evidence_source).ok();
        trace.context_evidence_source = Some(context_evidence_source);
        runtime
            .emit_approved_tool_context_signal(&session, &executing_task, next_sequence_no, &trace)
            .await?;
        Ok(ApprovedToolModelLoopReplay {
            session,
            executing_task,
            messages,
            approval_source,
            context_evidence_base,
            remaining_model_steps: None,
            unknown_or_invisible_reject_count: 0,
        })
    }
}

pub(crate) struct ApprovedToolContinuationOrchestrator;

impl ApprovedToolContinuationOrchestrator {
    pub(crate) fn build_recovery_note(
        prompt_context: &SessionPromptContext,
        sources: &PromptContextSourceData,
        profile_state: &str,
        profile_note: &str,
    ) -> String {
        let mut note = match prompt_context.through_sequence_no {
            Some(through_sequence_no) => format!(
                "projection={} through={} memory_recall={}",
                prompt_context.projection_source, through_sequence_no, sources.memory_recall_state
            ),
            None => format!(
                "projection={} memory_recall={}",
                prompt_context.projection_source, sources.memory_recall_state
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
        note.push_str(&sources.memories.len().to_string());
        note.push_str(" memory_recall_note=");
        note.push_str(&sources.memory_recall_note);
        if let Some(error_category) = sources.memory_recall_error {
            note.push_str(" memory_recall_error=");
            note.push_str(error_category.as_str());
        }
        note.push_str(" profile_context=");
        note.push_str(profile_state);
        note.push_str(" profile_facts=");
        note.push_str(&sources.profile_facts.len().to_string());
        note.push_str(" profile_context_note=");
        note.push_str(profile_note);
        note
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn approval_replay_rechecks_persisted_team_owner() -> Result<()> {
        use std::{path::Path, sync::Arc};
        use zen_agent_adapters::SqliteRuntimeStateStore;
        use zen_agent_domain::{ApprovalTtlPolicy, ExecutionOrigin, OrgRole, TeamUser, UserId};
        use zen_agent_ports::TeamIdentityStorePort;

        use crate::{
            team_execution::TeamExecutionService, workspace::WorkspaceService, RuntimeBuilder,
        };

        let temp = tempfile::tempdir()?;
        let path = temp.path().join("state.db");
        let ttl = ApprovalTtlPolicy::new(600, 28800, 86400)?;
        let store =
            Arc::new(SqliteRuntimeStateStore::connect_v0200_fenced(&path, ttl.clone()).await?);
        let user = TeamUser {
            user_id: UserId(uuid::Uuid::new_v4()),
            display_name: "owner".into(),
            org_role: OrgRole::Member,
            enabled: true,
        };
        store.create_user(&user).await?;
        let actor = ActorContext::from_verified(&user, ExecutionOrigin::LocalInteractive);
        let workspace = Arc::new(WorkspaceService::new(
            store.clone(),
            temp.path().join("users"),
        )?);
        let session = workspace.create_session(&actor, None, None).await?;
        let app = RuntimeBuilder::sqlite_defaults()
            .with_team_enforced(true)
            .with_team_risk_policy_path(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../packaging/policies/team-risk-policy.toml"),
            )
            .with_database_url(format!("sqlite://{}", path.display()))
            .with_sqlite_runtime_state_store((*store).clone())
            .with_workspace_root(temp.path().join("users"))
            .with_session_workspace(workspace)
            .build()
            .await?;
        let authority = Arc::new(store.v0200_approval_authority_store(ttl).await?);
        let task = TeamExecutionService::new(store.clone(), authority)
            .create_task(&actor, &session.session_id, "fixture".into())
            .await?;
        let runtime = app.architecture();
        let id = &session.session_id;
        let loaded = runtime
            .load_approved_tool_session(id, &task, Some(&actor))
            .await?;
        assert_eq!(&loaded.session_id, id);
        assert_eq!(loaded.owner_id, user.user_id);
        let denied = |result: Result<SessionRecord>| {
            assert!(matches!(result, Err(error) if error.to_string() == "team.execution.denied"));
        };
        denied(runtime.load_approved_tool_session(id, &task, None).await);
        // Session ownership alone would allow a stale turn for this still-enabled owner.
        let mut stale = task.clone();
        stale.turn_id = uuid::Uuid::new_v4().to_string();
        denied(
            runtime
                .load_approved_tool_session(id, &stale, Some(&actor))
                .await,
        );
        store.set_user_enabled(&user.user_id, false).await?;
        denied(
            runtime
                .load_approved_tool_session(id, &task, Some(&actor))
                .await,
        );
        Ok(())
    }

    #[test]
    fn approved_tool_continuation_prompt_uses_working_directory() -> Result<()> {
        let working_directory = std::path::Path::new("workspace/project-a");
        let (messages, _) = assemble_replay_messages_with_trace_and_pressure(
            "default",
            working_directory,
            &[],
            &[],
            &[],
            &[],
            &[],
            &[],
            &[],
            None,
            CompressionPromptContext::compressed_only(None),
            &[],
            Default::default(),
            false,
            None,
            None,
            None,
            None,
            &zen_agent_domain::ContextBudgetPolicy::legacy_default(),
            PromptPressureInput::default(),
            0,
            0,
            0,
            "projection=none".to_owned(),
        )?;
        assert!(messages[0]
            .content
            .contains("Working directory: `workspace/project-a`."));
        Ok(())
    }
}
