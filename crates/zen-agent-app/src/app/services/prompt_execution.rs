use anyhow::{anyhow, Result};
use serde_json::json;
use uuid::{Uuid, Version};
use zen_agent_domain::{ApprovalSource, SessionId, TaskLifecycleState, TaskRecord};

use super::super::contracts::PromptSubmitExecutor;
use super::model_call_start::{ModelCallStartInput, ModelCallStartService};
use crate::app::core_types::{
    ApprovedToolContinuationInput, ExecuteToolCallInput, PreparedBackgroundPromptSubmit,
    PreparedInlinePromptSubmit, PreparedModelCompletionAttempt,
    PreparedModelCompletionContinuation, PreparedModelPromptSubmit, PreparedPromptGuardInput,
    PreparedPromptSubmit, PreparedSubmitEvidenceInput, PreparedSubmitForSessionInput,
    PreparedSubmitPromptContextInput, PreparedSubmitSessionInput, PreparedSubmitSkillContextInput,
    PreparedSubmitUserPromptInput, PreparedTaskSubmitBranch, PromptExecutionMode,
    RegisteredToolCallAppOutcome, RegisteredToolExecutionOutcome, RegisteredToolExecutionResult,
    TaskTransitionInput, ToolCallExecutionOutcome, ToolTaskTransitionIntent,
};
use crate::session::workflow::prompt_execution::PromptExecutionWorkflow;
use crate::task::workflow::{
    approvals::parse_approval_prompt,
    background_jobs::{parse_background_echo_prompt, parse_background_unsupported_prompt},
    tool_calls::parse_tool_prompt,
};

#[derive(Clone)]
pub(crate) struct PromptExecutionEngineDeps;

#[derive(Clone)]
pub(crate) struct PromptExecutionEngine {
    #[allow(dead_code)]
    deps: PromptExecutionEngineDeps,
}

#[derive(Debug)]
pub(crate) struct AdmittedForegroundPrompt {
    pub mode: crate::session::api::SubmitPromptDispatchMode,
    pub ack: crate::session::api::SubmitPromptResult,
    pub prepared: PreparedPromptSubmit,
}

pub(crate) enum AdmitSubmitOutcome {
    Foreground(AdmittedForegroundPrompt),
    Background(crate::session::api::SubmitPromptResult),
}

fn resolve_submit_dispatch_mode(
    client_turn_id: &Option<String>,
    ingress: &crate::session::api::TrustedIngressContext,
) -> Result<(
    String,
    ApprovalSource,
    crate::session::api::SubmitPromptDispatchMode,
)> {
    match client_turn_id {
        Some(value) => {
            let parsed = Uuid::parse_str(value).map_err(|_| anyhow!("prompt.turn_id.invalid"))?;
            if parsed.is_nil() || parsed.get_version() != Some(Version::Random) {
                return Err(anyhow!("prompt.turn_id.invalid"));
            }
            Ok((
                parsed.to_string(),
                ingress.approval_source(),
                ingress.dispatch_mode(),
            ))
        }
        None => Ok((
            Uuid::new_v4().to_string(),
            ingress.approval_source(),
            ingress.dispatch_mode(),
        )),
    }
}

impl PromptExecutionEngine {
    pub(crate) fn new(deps: PromptExecutionEngineDeps) -> Self {
        Self { deps }
    }

    pub(crate) const fn service_name(&self) -> &'static str {
        "prompt_execution"
    }

    pub(crate) async fn execute_submit_inline(
        &self,
        executor: &dyn PromptSubmitExecutor,
        input: crate::session::api::SubmitPromptInput,
    ) -> Result<crate::session::api::SubmitPromptResult> {
        match self.admit_submit_through_skills(executor, input).await? {
            AdmitSubmitOutcome::Background(result) => Ok(result),
            AdmitSubmitOutcome::Foreground(admitted) => {
                self.execute_prepared_task_submit_for_scheduler(executor, admitted.prepared)
                    .await
            }
        }
    }

    pub(crate) async fn admit_foreground_submit(
        &self,
        executor: &dyn PromptSubmitExecutor,
        input: crate::session::api::SubmitPromptInput,
    ) -> Result<AdmittedForegroundPrompt> {
        match self.admit_submit_through_skills(executor, input).await? {
            AdmitSubmitOutcome::Foreground(admitted) => Ok(admitted),
            AdmitSubmitOutcome::Background(_) => {
                Err(anyhow!("prompt.admit.background_unsupported"))
            }
        }
    }

    pub(crate) async fn execute_prepared_task_submit_for_scheduler(
        &self,
        executor: &dyn PromptSubmitExecutor,
        prepared: PreparedPromptSubmit,
    ) -> Result<crate::session::api::SubmitPromptResult> {
        self.execute_prepared_task_submit(executor, prepared).await
    }

    pub(crate) async fn admit_submit_through_skills(
        &self,
        executor: &dyn PromptSubmitExecutor,
        input: crate::session::api::SubmitPromptInput,
    ) -> Result<AdmitSubmitOutcome> {
        self.admit_submit_from_ingress(
            executor,
            input,
            crate::session::api::TrustedIngressContext::unclassified(),
        )
        .await
    }

    pub(crate) async fn admit_submit_from_ingress(
        &self,
        executor: &dyn PromptSubmitExecutor,
        input: crate::session::api::SubmitPromptInput,
        ingress: crate::session::api::TrustedIngressContext,
    ) -> Result<AdmitSubmitOutcome> {
        self.admit_submit_from_ingress_mode(executor, input, ingress, false)
            .await
    }

    pub(crate) async fn admit_remote_submit(
        &self,
        executor: &dyn PromptSubmitExecutor,
        input: crate::session::api::SubmitPromptInput,
        ingress: crate::session::api::TrustedIngressContext,
    ) -> Result<AdmittedForegroundPrompt> {
        if !matches!(
            ingress.origin(),
            Some(
                zen_agent_domain::ExecutionOrigin::RemoteHttp
                    | zen_agent_domain::ExecutionOrigin::RemoteSse
            )
        ) || !input.skill_names.is_empty()
            || input.turn_id.is_none()
        {
            return Err(anyhow!("remote.prompt.invalid_authority"));
        }
        match self
            .admit_submit_from_ingress_mode(executor, input, ingress, true)
            .await?
        {
            AdmitSubmitOutcome::Foreground(value) => Ok(value),
            AdmitSubmitOutcome::Background(_) => {
                Err(anyhow!("remote.prompt.background_not_allowed"))
            }
        }
    }

    async fn admit_submit_from_ingress_mode(
        &self,
        executor: &dyn PromptSubmitExecutor,
        input: crate::session::api::SubmitPromptInput,
        ingress: crate::session::api::TrustedIngressContext,
        remote: bool,
    ) -> Result<AdmitSubmitOutcome> {
        let crate::session::api::SubmitPromptInput {
            session_id,
            turn_id,
            prompt_text,
            skill_names,
        } = input;
        let (turn_id, _, mode) = resolve_submit_dispatch_mode(&turn_id, &ingress)?;
        let prepared_session = executor
            .prepare_submit_session(PreparedSubmitSessionInput {
                session_id,
                ingress,
            })
            .await?;
        let approval_source = prepared_session.ingress.approval_source();
        let memory_authority = if prepared_session.ingress.origin()
            == Some(zen_agent_domain::ExecutionOrigin::LocalInteractive)
            && prepared_session.ingress.allows_reusable()
        {
            crate::memory::workflow::archivist_source::MemoryArchivistAuthority::LocalUser
        } else {
            crate::memory::workflow::archivist_source::MemoryArchivistAuthority::Unknown
        };
        let session = prepared_session.session;
        let branch = if remote {
            PreparedTaskSubmitBranch::Model
        } else {
            self.resolve_prepared_submit_branch(&prompt_text, PromptExecutionMode::Normal)
        };
        let subagent_preset = prepared_session
            .ingress
            .subagent_preset_for(session.owner_id)?;
        if subagent_preset.is_some() {
            anyhow::ensure!(
                matches!(branch, PreparedTaskSubmitBranch::Model),
                "subagent.foreground_required"
            );
            executor.ensure_subagents_available()?;
        }
        let parallel_research =
            subagent_preset == Some(zen_agent_domain::SubagentPreset::WebResearch);
        if parallel_research {
            executor.ensure_parallel_research_available()?;
        }
        let reserved_foreground = if matches!(branch, PreparedTaskSubmitBranch::Background { .. }) {
            None
        } else {
            let task_id = zen_agent_domain::TaskId(Uuid::new_v4());
            let context =
                executor.register_foreground_turn(&session.session_id, &turn_id, &task_id)?;
            executor
                .bind_history_ingress(&context, &session, &prepared_session.ingress)
                .await;
            Some((task_id, context))
        };
        struct ForegroundTurnAbandonGuard<'a> {
            executor: &'a dyn PromptSubmitExecutor,
            context: Option<crate::session::cancellation::TurnExecutionContext>,
        }
        impl Drop for ForegroundTurnAbandonGuard<'_> {
            fn drop(&mut self) {
                if let Some(context) = self.context.take() {
                    self.executor.abandon_foreground_turn(&context);
                }
            }
        }
        let mut abandon_guard = ForegroundTurnAbandonGuard {
            executor,
            context: reserved_foreground
                .as_ref()
                .map(|(_, context)| context.clone()),
        };
        let result = async {
            let skill_resolution = if remote {
                crate::session::workflow::skill_attachment::SkillAttachmentResolution::default()
            } else {
                executor
                    .resolve_submit_skill_attachments(&session, &skill_names)
                    .await?
            };
            let research = matches!(branch, PreparedTaskSubmitBranch::Model)
                && crate::retrieval::research_run::explicitly_selected(
                    &skill_names,
                    &skill_resolution,
                );
            if research {
                anyhow::ensure!(
                    subagent_preset != Some(zen_agent_domain::SubagentPreset::Readonly),
                    "subagent.readonly_research_conflict"
                );
                executor.ensure_research_workflow_available()?;
            }
            let prompt_context = executor
                .load_submit_prompt_context(PreparedSubmitPromptContextInput {
                    // Model submissions compact once, after required knowledge is checked.
                    allow_llm_compaction: !matches!(branch, PreparedTaskSubmitBranch::Model),
                    session: session.clone(),
                })
                .await?;
            let prompt_context = prompt_context.prompt_context;
            let planned_task = executor
                .create_submit_prompt_task(
                    &session,
                    prompt_text.clone(),
                    reserved_foreground
                        .as_ref()
                        .map(|(task_id, _)| task_id.clone()),
                    turn_id,
                    subagent_preset,
                )
                .await?;
            let mut next_sequence_no = prompt_context.latest_sequence_no + 1;
            next_sequence_no = executor
                .record_submit_user_prompt(PreparedSubmitUserPromptInput {
                    memory_authority,
                    session: session.clone(),
                    planned_task: planned_task.clone(),
                    prompt_text: prompt_text.clone(),
                    next_sequence_no,
                })
                .await?;
            if let Some((_, context)) = &reserved_foreground {
                context.bind_accepted_web_research_turn(&session, &prepared_session.ingress);
            }
            let guard = executor
                .evaluate_prepared_submit_guard(PreparedPromptGuardInput {
                    session: session.clone(),
                    prompt_text: prompt_text.clone(),
                    planned_task,
                    next_sequence_no,
                    source_kind: zen_agent_domain::PromptGuardSourceKind::UserPrompt,
                })
                .await?;
            next_sequence_no = guard.next_sequence_no;
            let planned_task = guard.planned_task;
            next_sequence_no = executor
                .record_submit_skill_context(PreparedSubmitSkillContextInput {
                    session: session.clone(),
                    planned_task: planned_task.clone(),
                    skill_resolution: skill_resolution.clone(),
                    next_sequence_no,
                })
                .await?;
            if parallel_research {
                executor
                    .start_parallel_research_root(&session, &planned_task)
                    .await?;
            } else if research {
                executor.start_research_run(&session, &planned_task).await?;
            }
            if let PreparedTaskSubmitBranch::Background {
                job_type,
                payload_json,
            } = branch
            {
                let result = executor
                    .register_background_prompt(PreparedBackgroundPromptSubmit {
                        session,
                        planned_task,
                        job_type,
                        payload_json,
                        next_sequence_no,
                    })
                    .await?;
                return Ok(AdmitSubmitOutcome::Background(result));
            }
            let last_event_type = Some(
                if next_sequence_no > guard.next_sequence_no {
                    "SkillContextSkipped"
                } else {
                    "PromptGuardVerdictRecorded"
                }
                .to_owned(),
            );
            let ack = crate::session::api::SubmitPromptResult {
                session_id: session.session_id.0.to_string(),
                turn_id: planned_task.turn_id.clone(),
                lifecycle_state: session.lifecycle_state.as_str().to_owned(),
                workspace_id: session.workspace_id.clone(),
                assistant_text: String::new(),
                runtime_event_count: (next_sequence_no - 1) as usize,
                last_event_type,
                task_id: planned_task.task_id.0.to_string(),
                task_lifecycle_state: planned_task.lifecycle_state.as_str().to_owned(),
                approval_request_id: None,
                approval_request_state: None,
                background_job_id: None,
                background_job_state: None,
            };
            Ok(AdmitSubmitOutcome::Foreground(AdmittedForegroundPrompt {
                mode,
                ack,
                prepared: PreparedPromptSubmit {
                    turn_context: reserved_foreground
                        .as_ref()
                        .map(|(_, context)| context.clone())
                        .expect("foreground branch has turn context"),
                    branch,
                    session,
                    prompt_text,
                    skill_resolution,
                    prompt_context,
                    planned_task,
                    next_sequence_no,
                    channel_evidence_snapshot: None,
                    prompt_mode: crate::app::core_types::PromptExecutionMode::Normal,
                    approval_source,
                    ingress: prepared_session.ingress.clone(),
                },
            }))
        }
        .await;
        if result.is_ok() {
            abandon_guard.context.take();
        }
        drop(abandon_guard);
        result
    }

    pub(crate) async fn execute_prepared_submit_for_session(
        &self,
        executor: &dyn PromptSubmitExecutor,
        input: PreparedSubmitForSessionInput,
    ) -> Result<crate::session::api::SubmitPromptResult> {
        let PreparedSubmitForSessionInput {
            ingress,
            session,
            prompt_text,
            skill_resolution,
            gateway_ingress,
            channel_evidence,
            prompt_mode,
            reserved_task_id,
        } = input;
        let prepared_session = executor
            .prepare_submit_session(PreparedSubmitSessionInput {
                session_id: session.session_id.0.to_string(),
                ingress,
            })
            .await?;
        anyhow::ensure!(
            prepared_session.session == session,
            "team.execution.session_mismatch"
        );
        let ingress = prepared_session.ingress;
        let branch = self.resolve_prepared_submit_branch(&prompt_text, prompt_mode);
        let prompt_context = executor
            .load_submit_prompt_context(PreparedSubmitPromptContextInput {
                allow_llm_compaction: !matches!(branch, PreparedTaskSubmitBranch::Model),
                session: session.clone(),
            })
            .await?;
        let prompt_context = prompt_context.prompt_context;
        let planned_task = executor
            .create_submit_prompt_task(
                &session,
                prompt_text.clone(),
                reserved_task_id,
                Uuid::new_v4().to_string(),
                None,
            )
            .await?;
        let turn_context = if matches!(branch, PreparedTaskSubmitBranch::Background { .. }) {
            None
        } else {
            Some(executor.register_foreground_turn(
                &session.session_id,
                &planned_task.turn_id,
                &planned_task.task_id,
            )?)
        };
        if let Some(context) = turn_context.as_ref() {
            executor
                .bind_history_ingress(context, &session, &ingress)
                .await;
        }
        let mut next_sequence_no = prompt_context.latest_sequence_no + 1;
        let evidence = match executor
            .record_submit_evidence(PreparedSubmitEvidenceInput {
                session: session.clone(),
                planned_task: planned_task.clone(),
                gateway_ingress,
                channel_evidence,
                next_sequence_no,
            })
            .await
        {
            Ok(value) => value,
            Err(error) => {
                if let Some(context) = &turn_context {
                    executor.abandon_foreground_turn(context);
                }
                return Err(error);
            }
        };
        next_sequence_no = evidence.next_sequence_no;
        let channel_evidence_snapshot = evidence.channel_evidence_snapshot;
        next_sequence_no = match executor
            .record_submit_user_prompt(PreparedSubmitUserPromptInput {
                memory_authority: if channel_evidence_snapshot.as_ref().is_some_and(|e| {
                    e.binding_state == "ACTIVE"
                        && e.identity_binding_id.is_some()
                        && e.thread_binding_id.is_some()
                }) {
                    crate::memory::workflow::archivist_source::MemoryArchivistAuthority::BoundUser
                } else {
                    crate::memory::workflow::archivist_source::MemoryArchivistAuthority::Unknown
                },
                session: session.clone(),
                planned_task: planned_task.clone(),
                prompt_text: prompt_text.clone(),
                next_sequence_no,
            })
            .await
        {
            Ok(value) => value,
            Err(error) => {
                if let Some(context) = &turn_context {
                    executor.abandon_foreground_turn(context);
                }
                return Err(error);
            }
        };
        let guard = match executor
            .evaluate_prepared_submit_guard(PreparedPromptGuardInput {
                session: session.clone(),
                prompt_text: prompt_text.clone(),
                planned_task,
                next_sequence_no,
                source_kind: PromptExecutionWorkflow::prompt_guard_source_kind(
                    channel_evidence_snapshot.is_some(),
                    prompt_mode,
                ),
            })
            .await
        {
            Ok(value) => value,
            Err(error) => {
                if let Some(context) = &turn_context {
                    executor.abandon_foreground_turn(context);
                }
                return Err(error);
            }
        };
        next_sequence_no = guard.next_sequence_no;
        let planned_task = guard.planned_task;
        next_sequence_no = match executor
            .record_submit_skill_context(PreparedSubmitSkillContextInput {
                session: session.clone(),
                planned_task: planned_task.clone(),
                skill_resolution: skill_resolution.clone(),
                next_sequence_no,
            })
            .await
        {
            Ok(value) => value,
            Err(error) => {
                if let Some(context) = &turn_context {
                    executor.abandon_foreground_turn(context);
                }
                return Err(error);
            }
        };

        if let PreparedTaskSubmitBranch::Background {
            job_type,
            payload_json,
        } = branch
        {
            return executor
                .register_background_prompt(PreparedBackgroundPromptSubmit {
                    session,
                    planned_task,
                    job_type,
                    payload_json,
                    next_sequence_no,
                })
                .await;
        }

        self.execute_prepared_task_submit(
            executor,
            PreparedPromptSubmit {
                turn_context: turn_context.expect("foreground branch has turn context"),
                branch,
                session,
                prompt_text,
                skill_resolution,
                prompt_context,
                planned_task,
                next_sequence_no,
                channel_evidence_snapshot,
                prompt_mode,
                approval_source: ApprovalSource::ExistingClient,
                ingress,
            },
        )
        .await
    }

    async fn execute_prepared_task_submit(
        &self,
        executor: &dyn PromptSubmitExecutor,
        input: PreparedPromptSubmit,
    ) -> Result<crate::session::api::SubmitPromptResult> {
        let branch = input.branch.clone();
        let turn_context = input.turn_context.clone();
        let result = match branch {
            PreparedTaskSubmitBranch::Background {
                job_type,
                payload_json,
            } => {
                executor
                    .register_background_prompt(PreparedBackgroundPromptSubmit {
                        session: input.session,
                        planned_task: input.planned_task,
                        job_type,
                        payload_json,
                        next_sequence_no: input.next_sequence_no,
                    })
                    .await
            }
            PreparedTaskSubmitBranch::Tool { tool_prompt } => {
                let inline = self.prepare_inline_submit(executor, input).await?;
                executor.execute_tool_prompt(inline, tool_prompt).await
            }
            PreparedTaskSubmitBranch::RetiredToolAlias => {
                let inline = self.prepare_inline_submit(executor, input).await?;
                executor.reject_retired_tool_alias(inline).await
            }
            PreparedTaskSubmitBranch::Approval { requested_action } => {
                let inline = self.prepare_inline_submit(executor, input).await?;
                executor
                    .request_prompt_approval(inline, requested_action)
                    .await
            }
            PreparedTaskSubmitBranch::Model => {
                let inline = self.prepare_inline_submit(executor, input).await?;
                self.execute_model_prompt_branch(executor, inline).await
            }
        };
        match &result {
            Ok(reply) if reply.task_lifecycle_state == "WAITING_APPROVAL" => {}
            _ if turn_context.has_terminal_winner() => {}
            _ => executor.abandon_foreground_turn(&turn_context),
        }
        result
    }

    fn resolve_prepared_submit_branch(
        &self,
        prompt_text: &str,
        prompt_mode: PromptExecutionMode,
    ) -> PreparedTaskSubmitBranch {
        if prompt_mode != crate::app::core_types::PromptExecutionMode::Normal {
            return PreparedTaskSubmitBranch::Model;
        }
        if let Some(echo_text) = parse_background_echo_prompt(prompt_text) {
            return PreparedTaskSubmitBranch::Background {
                job_type: "background:echo".to_owned(),
                payload_json: json!({ "text": echo_text }).to_string(),
            };
        }
        if let Some(unsupported_text) = parse_background_unsupported_prompt(prompt_text) {
            return PreparedTaskSubmitBranch::Background {
                job_type: "background:unsupported".to_owned(),
                payload_json: json!({ "text": unsupported_text }).to_string(),
            };
        }
        if let Some(tool_prompt) = parse_tool_prompt(prompt_text) {
            return PreparedTaskSubmitBranch::Tool { tool_prompt };
        }
        if prompt_text.starts_with("tool:echo ") || prompt_text.trim() == "tool:echo" {
            return PreparedTaskSubmitBranch::RetiredToolAlias;
        }
        if let Some(requested_action) = parse_approval_prompt(prompt_text) {
            return PreparedTaskSubmitBranch::Approval { requested_action };
        }
        PreparedTaskSubmitBranch::Model
    }

    async fn execute_model_prompt_branch(
        &self,
        executor: &dyn PromptSubmitExecutor,
        inline: PreparedInlinePromptSubmit,
    ) -> Result<crate::session::api::SubmitPromptResult> {
        let prepared = executor.prepare_model_prompt(inline).await?;
        prepared.inline.turn_context.checkpoint()?;
        let mut next_sequence_no = prepared.inline.next_sequence_no;
        executor
            .emit_knowledge_retrieval_signal(&prepared, &mut next_sequence_no)
            .await?;
        if let Some(result) = executor
            .abort_model_prompt_if_knowledge_blocked(&prepared, &mut next_sequence_no)
            .await?
        {
            return Ok(result);
        }
        executor
            .emit_model_context_signal(&prepared, &mut next_sequence_no)
            .await?;
        if let Some(result) = executor
            .abort_model_prompt_if_context_exhausted(&prepared, &mut next_sequence_no)
            .await?
        {
            return Ok(result);
        }
        executor
            .append_inline_execution_started(&prepared, &mut next_sequence_no)
            .await?;
        let inline = prepared.inline;
        self.execute_model_turn_loop(
            executor,
            PreparedModelPromptSubmit {
                skill_resolution: inline.skill_resolution,
                turn_context: inline.turn_context,
                session: inline.session,
                executing_task: inline.executing_task,
                messages: prepared.messages,
                next_sequence_no,
                prompt_mode: inline.prompt_mode,
                approval_source: inline.approval_source,
                context_planning_seed: prepared.context_planning_seed,
                context_evidence_base: prepared.context_evidence_base,
            },
        )
        .await
    }

    async fn execute_model_turn_loop(
        &self,
        executor: &dyn PromptSubmitExecutor,
        input: PreparedModelPromptSubmit,
    ) -> Result<crate::session::api::SubmitPromptResult> {
        let PreparedModelPromptSubmit {
            skill_resolution,
            turn_context,
            session,
            executing_task,
            messages,
            mut next_sequence_no,
            prompt_mode,
            approval_source,
            mut context_planning_seed,
            context_evidence_base,
        } = input;
        let mut task_events = Vec::new();
        let started = ModelCallStartService::prepare_model_call_start(
            executor,
            ModelCallStartInput {
                turn_context: turn_context.clone(),
                session: session.clone(),
                executing_task: executing_task.clone(),
                prompt_mode,
            },
            &mut task_events,
            &mut next_sequence_no,
        )
        .await?;
        let attempt = executor
            .execute_model_completion_with_reactive_retry(PreparedModelCompletionAttempt {
                skill_resolution,
                turn_context: turn_context.clone(),
                session: session.clone(),
                executing_task: executing_task.clone(),
                messages: messages.clone(),
                next_sequence_no,
                metadata: started.metadata,
                tools: started.tools,
                context_planning_seed: context_planning_seed.clone(),
                context_evidence_base: context_evidence_base.clone(),
            })
            .await?;
        context_planning_seed.pin_skill_attachments(&attempt.selected_skill_slots);
        executor
            .continue_model_completion_after_attempt(PreparedModelCompletionContinuation {
                turn_context,
                session,
                executing_task,
                messages,
                next_sequence_no: attempt.next_sequence_no,
                prompt_mode,
                initial_completion: attempt.completion,
                initial_reasoning_content: attempt.reasoning_content,
                request_tools: attempt.request_tools,
                tool_name_projection: attempt.tool_name_projection,
                approval_source,
                context_planning_seed,
                context_evidence_base,
            })
            .await
    }

    async fn prepare_inline_submit(
        &self,
        executor: &dyn PromptSubmitExecutor,
        input: PreparedPromptSubmit,
    ) -> Result<PreparedInlinePromptSubmit> {
        let executing_task = executor
            .prepare_inline_submit_task(TaskTransitionInput {
                task: input.planned_task,
                next: TaskLifecycleState::Executing,
                reason: "starting inline execution".to_owned(),
            })
            .await?
            .task;
        Ok(PreparedInlinePromptSubmit {
            turn_context: input.turn_context,
            session: input.session,
            prompt_text: input.prompt_text,
            skill_resolution: input.skill_resolution,
            prompt_context: input.prompt_context,
            executing_task,
            next_sequence_no: input.next_sequence_no,
            channel_evidence_snapshot: input.channel_evidence_snapshot,
            prompt_mode: input.prompt_mode,
            approval_source: input.approval_source,
            ingress: input.ingress,
        })
    }

    pub(crate) async fn execute_tool_call(
        &self,
        executor: &dyn PromptSubmitExecutor,
        input: ExecuteToolCallInput,
    ) -> Result<RegisteredToolCallAppOutcome> {
        let turn_context = input.turn_context.clone();
        let fallback_task = input.task.clone();
        let mut outcome = match executor.execute_tool_call(input).await? {
            ToolCallExecutionOutcome::Completed(outcome) => outcome,
            ToolCallExecutionOutcome::Failed(failure) => {
                executor
                    .apply_foreground_tool_failure(failure, turn_context, fallback_task)
                    .await?;
                unreachable!("foreground tool failure always returns an error")
            }
        };
        if let RegisteredToolCallAppOutcome::Executed(executed) = &mut outcome {
            self.apply_pending_tool_transitions(executor, executed)
                .await?;
        }
        Ok(outcome)
    }

    pub(crate) async fn execute_approved_tool_call(
        &self,
        executor: &dyn PromptSubmitExecutor,
        input: ApprovedToolContinuationInput,
    ) -> Result<RegisteredToolCallAppOutcome> {
        let turn_context = input.turn_context.clone();
        let fallback_task = input.task.clone();
        let mut outcome = match executor.execute_approved_tool_call(input).await? {
            RegisteredToolExecutionResult::Executed(outcome) => outcome,
            RegisteredToolExecutionResult::WaitingApproval(approval) => {
                return Ok(RegisteredToolCallAppOutcome::WaitingApproval(approval));
            }
            RegisteredToolExecutionResult::Failed(failure) => {
                executor
                    .apply_foreground_tool_failure(failure, turn_context, fallback_task)
                    .await?;
                unreachable!("foreground tool failure always returns an error")
            }
        };
        self.apply_pending_tool_transitions(executor, &mut outcome)
            .await?;
        Ok(RegisteredToolCallAppOutcome::Executed(outcome))
    }

    pub(crate) async fn apply_recommended_tool_transition(
        &self,
        executor: &dyn PromptSubmitExecutor,
        session_id: &SessionId,
        outcome: &mut RegisteredToolExecutionOutcome,
    ) -> Result<()> {
        let Some(recommendation) = outcome.recommended_task_transition.take() else {
            return Ok(());
        };
        let transition = executor
            .apply_recommended_tool_transition(
                session_id,
                outcome.task.clone(),
                recommendation,
                outcome.next_sequence_no,
            )
            .await?;
        outcome.task = transition.task;
        outcome.next_sequence_no = transition.next_sequence_no;
        Ok(())
    }

    async fn apply_pending_tool_transitions(
        &self,
        executor: &dyn PromptSubmitExecutor,
        outcome: &mut RegisteredToolExecutionOutcome,
    ) -> Result<()> {
        let transitions = std::mem::take(&mut outcome.pending_task_transitions);
        for intent in transitions {
            let task = self.apply_tool_transition_intent(executor, intent).await?;
            outcome.task = task;
        }
        Ok(())
    }

    async fn apply_tool_transition_intent(
        &self,
        executor: &dyn PromptSubmitExecutor,
        intent: ToolTaskTransitionIntent,
    ) -> Result<TaskRecord> {
        let task = executor.apply_tool_transition_intent(intent).await?.task;
        if matches!(
            task.lifecycle_state,
            TaskLifecycleState::Completed
                | TaskLifecycleState::Failed
                | TaskLifecycleState::Canceled
        ) {
            let _ = executor.observe_terminal_task(&task).await;
        }
        Ok(task)
    }
}
