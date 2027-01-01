#[cfg(test)]
mod endpoint_tests;
mod replay;

pub(crate) use replay::{ApprovedTurn, TurnJournal, APPROVED_MODEL_ROUTE};

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use zen_agent_domain::{
    ActorContext, ModelMessage, ModelToolCall, SessionId, SessionRecord, TaskEventRecord,
    TaskLifecycleState, TaskRecord,
};

use crate::{
    app::core_types::{
        ApprovalResponseResolution, ApprovedToolContinuationInput,
        ApprovedToolContinuationPreparation, RegisteredToolCallAppOutcome,
        RegisteredToolExecutionOutcome,
    },
    session::{
        cancellation::{TurnExecutionContext, TurnPhase},
        context_planning::{
            candidate::{refresh_seed_for_messages, ContextPlanningSeed},
            estimator::CharFallbackContextUnitEstimator,
        },
        context_service::PromptContextSnapshot,
        workflow::submit_prompt::{refresh_turn_message_pressure, PromptAssemblyTrace},
    },
    task::api::ApprovalResponseResult,
};

pub(crate) struct ApprovedToolModelLoopReplayInput {
    pub turn_context: TurnExecutionContext,
    pub turn: replay::ResumedExchanges,
    pub session: SessionRecord,
    pub executing_task: TaskRecord,
    pub approval_source: zen_agent_domain::ApprovalSource,
}

pub(crate) struct ApprovedToolModelLoopReplay {
    pub session: SessionRecord,
    pub executing_task: TaskRecord,
    pub messages: Vec<ModelMessage>,
    pub approval_source: zen_agent_domain::ApprovalSource,
    pub context_evidence_base: crate::session::context_evidence::AttemptEvidenceBase,
    pub context_planning_seed: ContextPlanningSeed,
    pub route: replay::ApprovedModelRoute,
    pub remaining_model_steps: usize,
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

    async fn preflight_approved_turn(
        &self,
        session: &SessionRecord,
        resolution: &ApprovalResponseResolution,
        turn: &TurnExecutionContext,
        approved: ModelToolCall,
    ) -> Result<ApprovedTurn>;

    async fn load_approved_tool_prompt_context(
        &self,
        session: &SessionRecord,
        task: &TaskRecord,
        turn: &TurnExecutionContext,
        prompt_sequence: i64,
    ) -> Result<PromptContextSnapshot>;

    async fn authorize_replayed_tool_results(
        &self,
        session: &SessionRecord,
        turn: &TurnExecutionContext,
        messages: &mut [ModelMessage],
    ) -> Result<()>;

    async fn emit_approved_tool_context_signal(
        &self,
        session: &SessionRecord,
        executing_task: &TaskRecord,
        next_sequence_no: &mut i64,
        trace: &PromptAssemblyTrace,
        turn: &TurnExecutionContext,
        knowledge: &crate::app::services::knowledge::KnowledgePromptOutcome,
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

        anyhow::ensure!(
            resolution.task.lifecycle_state == TaskLifecycleState::WaitingApproval
                && resolution.session_id == resolution.task.session_id
                && turn_context.task_id() == resolution.task.task_id.0.to_string()
                && turn_context.turn_id() == resolution.task.turn_id
                && turn_context.session_id() == resolution.session_id.0.to_string()
                && action.is_some() != scoped.is_some(),
            "approval.correlation.mismatch"
        );
        let (mut outcome, replay_plan, session) = {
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
            let replay_plan = if completion_mode == "model_turn_loop" {
                let plan = runtime
                    .preflight_approved_turn(
                        &session,
                        &resolution,
                        &turn_context,
                        ModelToolCall {
                            tool_call_id: provider_tool_call_id.clone(),
                            tool_name: tool_name.clone(),
                            arguments_json: input_json.clone(),
                        },
                    )
                    .await?;
                turn_context.checkpoint()?;
                Some(plan)
            } else {
                None
            };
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
            (outcome, replay_plan, session)
        };
        let scope = replay_plan.as_ref().map(|turn| turn.route_scope(&session));
        let finish = async {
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

            let task = if let Some(turn) = replay_plan {
                turn_context.checkpoint()?;
                let mut next_sequence_no = outcome.next_sequence_no;
                // The approved tool may have run across a change in Team membership.
                let session = runtime
                    .load_approved_tool_session(&session_id, &outcome.task, turn_context.actor())
                    .await?;
                let replay = ApprovedToolContinuationService::prepare_model_loop_replay(
                    runtime,
                    ApprovedToolModelLoopReplayInput {
                        turn_context,
                        turn: turn.complete(outcome.tool_result_message)?,
                        session,
                        executing_task: outcome.task,
                        approval_source: resolution.approval_source,
                    },
                    &mut next_sequence_no,
                )
                .await?;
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
        };
        match scope {
            Some(scope) => zen_agent_ports::with_model_route_scope(scope, finish).await,
            None => finish.await,
        }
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
            turn_context,
            turn,
            session,
            executing_task,
            approval_source,
        } = input;
        let snapshot = runtime
            .load_approved_tool_prompt_context(
                &session,
                &executing_task,
                &turn_context,
                turn.prompt_sequence,
            )
            .await?;
        let mut messages = snapshot.messages;
        anyhow::ensure!(
            messages
                .last()
                .is_some_and(|m| m.role == zen_agent_domain::ModelMessageRole::User
                    && m.content == executing_task.input_text),
            "approval.prompt_mismatch"
        );
        messages.extend(turn.messages);
        runtime
            .authorize_replayed_tool_results(&session, &turn_context, &mut messages)
            .await?;
        turn_context.checkpoint()?;
        let context_planning_seed = refresh_seed_for_messages(
            &snapshot.context_planning_seed,
            &messages,
            &CharFallbackContextUnitEstimator,
        );
        let mut trace = snapshot.prompt_trace;
        refresh_turn_message_pressure(&mut trace, &messages, &context_planning_seed);
        let context_evidence_base =
            crate::session::context_evidence::AttemptEvidenceBase::from_trace(&mut trace);
        runtime
            .emit_approved_tool_context_signal(
                &session,
                &executing_task,
                next_sequence_no,
                &trace,
                &turn_context,
                &snapshot.knowledge,
            )
            .await?;
        Ok(ApprovedToolModelLoopReplay {
            session,
            executing_task,
            messages,
            approval_source,
            context_evidence_base,
            context_planning_seed,
            route: turn.route,
            remaining_model_steps: turn.remaining_model_steps,
            unknown_or_invisible_reject_count: turn.unknown_or_invisible_reject_count,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::workflow::submit_prompt::{
        assemble_replay_messages_with_trace_and_pressure, CompressionPromptContext,
        PromptPressureInput,
    };

    #[derive(Clone, Default)]
    struct ApprovalModel {
        requests: std::sync::Arc<std::sync::atomic::AtomicUsize>,
        route_changed: std::sync::Arc<std::sync::atomic::AtomicBool>,
        route_id_changed: std::sync::Arc<std::sync::atomic::AtomicBool>,
        profile_revoked: std::sync::Arc<std::sync::atomic::AtomicBool>,
        revoke_at_dispatch: std::sync::Arc<std::sync::atomic::AtomicBool>,
        profiled_requests: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    }

    #[async_trait]
    impl zen_agent_ports::ChatModelPort for ApprovalModel {
        fn model_label(&self) -> String {
            if self.route_changed.load(std::sync::atomic::Ordering::SeqCst) {
                "other".into()
            } else {
                "original".into()
            }
        }

        fn max_context_units(&self) -> Option<u32> {
            Some(100_000)
        }

        fn primary_route(&self) -> zen_agent_ports::ModelRouteDescriptor {
            let mut route =
                zen_agent_ports::ModelRouteDescriptor::from_metadata(self.capability_metadata());
            if self
                .route_id_changed
                .load(std::sync::atomic::Ordering::SeqCst)
            {
                route.route_id = "different-route".into();
            }
            route
        }

        async fn validate_resume_route(&self) -> Result<()> {
            if zen_agent_ports::current_model_route_scope()
                .is_some_and(|scope| scope.profile_id.is_some())
            {
                anyhow::ensure!(
                    !self
                        .profile_revoked
                        .load(std::sync::atomic::Ordering::SeqCst),
                    "interaction.model_profile_unavailable"
                );
            }
            Ok(())
        }

        async fn complete_attempt_with_dispatch(
            &self,
            request: zen_agent_domain::ChatCompletionRequest,
            attempt: &zen_agent_ports::ModelAttemptContext,
            mut dispatch: zen_agent_ports::ModelDispatch<'_>,
        ) -> Result<zen_agent_ports::ChatCompletionWithUsage> {
            use std::sync::atomic::Ordering;
            dispatch.authorize().await?;
            if self.revoke_at_dispatch.swap(false, Ordering::SeqCst) {
                self.profile_revoked.store(true, Ordering::SeqCst);
            }
            dispatch
                .confirm_for(self, attempt.fallback_route_index)
                .await?;
            self.complete_attempt_with_usage(request, attempt).await
        }

        async fn complete(
            &self,
            request: zen_agent_domain::ChatCompletionRequest,
        ) -> Result<zen_agent_domain::ChatCompletionResult> {
            self.requests
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if zen_agent_ports::current_model_route_scope().is_some_and(|scope| {
                scope.session_id.is_some() && scope.profile_id.as_deref() == Some("profile-A")
            }) {
                self.profiled_requests
                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
            zen_agent_adapters::StubChatModel.complete(request).await
        }
    }

    #[derive(Clone, Copy)]
    enum ApprovalFault {
        Route,
        RouteAndPrompt,
        Prompt,
        NoSteps,
        RaisedLimitOnRestart,
        ChangedRouteIdOnRestart,
    }

    async fn assert_blocked_before_tool(fault: ApprovalFault, reason: &str) -> Result<()> {
        use std::sync::atomic::Ordering;
        use ApprovalFault::*;
        let dir = tempfile::tempdir()?;
        let db = dir.path().join("app.db");
        let migrated = zen_agent_adapters::migrate_approval_authority_v0200(&db).await?;
        let model = ApprovalModel::default();
        let build = |limit| {
            crate::RuntimeBuilder::sqlite_defaults()
                .with_database_url(format!("sqlite://{}", db.display()))
                .with_workspace_root(dir.path().join("workspace"))
                .with_max_model_tool_turns(limit)
                .build_with_chat_model(model.clone())
        };
        let limit = if matches!(fault, NoSteps | RaisedLimitOnRestart) {
            1
        } else {
            4
        };
        let app = build(limit).await?;
        let session = app.session().start_session().await?;
        let pending = app
            .session()
            .submit_prompt(
                session.session_id.clone(),
                "please request approval to echo hello".into(),
            )
            .await?;
        let id = pending.approval_request_id.expect("waiting for approval");
        model
            .route_changed
            .store(matches!(fault, Route | RouteAndPrompt), Ordering::SeqCst);
        model
            .route_id_changed
            .store(matches!(fault, ChangedRouteIdOnRestart), Ordering::SeqCst);
        let app = if matches!(fault, RaisedLimitOnRestart | ChangedRouteIdOnRestart) {
            drop(app);
            build(4).await?
        } else {
            app
        };
        if matches!(fault, Prompt | RouteAndPrompt) {
            let pool = sqlx::SqlitePool::connect_with(
                sqlx::sqlite::SqliteConnectOptions::new().filename(&migrated.database_path),
            )
            .await?;
            let changed = sqlx::query(
                "UPDATE runtime_events SET payload_json=json_set(payload_json,'$.prompt_text','changed') \
                 WHERE event_kind='UserPromptSubmitted'",
            )
            .execute(&pool)
            .await?;
            assert_eq!(changed.rows_affected(), 1);
            pool.close().await;
        }
        let result = app
            .task()
            .respond_approval(id, "approve".into(), "once".into())
            .await;
        assert!(
            result.is_err(),
            "unsafe approval reached model continuation"
        );
        assert!(result
            .unwrap_err()
            .chain()
            .any(|cause| cause.to_string() == reason));
        assert_eq!(model.requests.load(Ordering::SeqCst), 1);
        let events = app
            .session()
            .list_runtime_events_after(session.session_id, 0)
            .await?;
        assert!(!events
            .iter()
            .any(|event| event.event_kind == "ToolCallStarted"));
        Ok(())
    }

    #[tokio::test]
    async fn approval_replay_blocks_changed_model_route_before_tool() -> Result<()> {
        assert_blocked_before_tool(ApprovalFault::Route, "approval.model_route_unavailable").await
    }

    #[tokio::test]
    async fn approval_replay_checks_route_before_reading_prompt_body() -> Result<()> {
        assert_blocked_before_tool(
            ApprovalFault::RouteAndPrompt,
            "approval.model_route_unavailable",
        )
        .await?;
        assert_blocked_before_tool(ApprovalFault::Prompt, "approval.batch_mismatch").await
    }

    #[tokio::test]
    async fn approval_replay_does_not_reset_exhausted_model_steps() -> Result<()> {
        assert_blocked_before_tool(ApprovalFault::NoSteps, "approval.model_steps_exhausted").await
    }

    #[tokio::test]
    async fn approval_replay_restart_cannot_raise_original_step_limit() -> Result<()> {
        assert_blocked_before_tool(
            ApprovalFault::RaisedLimitOnRestart,
            "approval.model_steps_exhausted",
        )
        .await
    }

    #[tokio::test]
    async fn approval_replay_restart_requires_original_route_id() -> Result<()> {
        assert_blocked_before_tool(
            ApprovalFault::ChangedRouteIdOnRestart,
            "approval.model_route_unavailable",
        )
        .await
    }

    #[tokio::test]
    async fn approval_rechecks_profile_after_admission_before_dispatch() -> Result<()> {
        use std::sync::atomic::Ordering;
        let model = ApprovalModel::default();
        let app = crate::RuntimeTestBuilder::sqlite()
            .build_app_with_chat_model(model.clone())
            .await?;
        let session = app.session().start_session().await?;
        let pending = zen_agent_ports::with_model_route_scope(
            zen_agent_ports::ModelRouteScope {
                session_id: Some(session.session_id.clone()),
                project_id: None,
                profile_id: Some("profile-A".to_owned()),
            },
            app.session().submit_prompt(
                session.session_id.clone(),
                "please request approval to echo hello".into(),
            ),
        )
        .await?;
        assert_eq!(model.requests.load(Ordering::SeqCst), 1);
        model.revoke_at_dispatch.store(true, Ordering::SeqCst);
        let result = app
            .task()
            .respond_approval(
                pending.approval_request_id.expect("pending approval"),
                "approve".into(),
                "once".into(),
            )
            .await;
        assert!(model.profile_revoked.load(Ordering::SeqCst));
        assert_eq!(
            model.requests.load(Ordering::SeqCst),
            1,
            "no send after revocation"
        );
        assert!(result
            .unwrap_err()
            .chain()
            .any(|cause| cause.to_string() == "interaction.model_profile_unavailable"));
        let events = app
            .session()
            .list_runtime_events_after(session.session_id, 0)
            .await?;
        assert!(!events
            .iter()
            .any(|event| event.event_kind == "ProviderErrorClassified"));
        assert_eq!(
            events
                .iter()
                .filter(|event| event.event_kind == "ToolCallCompleted")
                .count(),
            1
        );
        Ok(())
    }

    #[tokio::test]
    async fn approval_replay_restores_profile_without_default_fallback() -> Result<()> {
        use std::sync::atomic::Ordering;
        for (restart, revoked) in [(false, false), (true, false), (true, true)] {
            let dir = tempfile::tempdir()?;
            let model = ApprovalModel::default();
            let build = || {
                crate::RuntimeBuilder::sqlite_defaults()
                    .with_database_url(format!("sqlite://{}", dir.path().join("app.db").display()))
                    .with_workspace_root(dir.path().join("workspace"))
                    .build_with_chat_model(model.clone())
            };
            let app = build().await?;
            let session = app.session().start_session().await?;
            let scope = zen_agent_ports::ModelRouteScope {
                session_id: Some(session.session_id.clone()),
                project_id: None,
                profile_id: Some("profile-A".to_owned()),
            };
            let pending = zen_agent_ports::with_model_route_scope(
                scope,
                app.session().submit_prompt(
                    session.session_id,
                    "please request approval to echo hello".into(),
                ),
            )
            .await?;
            assert_eq!(model.profiled_requests.load(Ordering::SeqCst), 1);
            let app = if restart {
                drop(app);
                build().await?
            } else {
                app
            };
            model.profile_revoked.store(revoked, Ordering::SeqCst);
            let result = app
                .task()
                .respond_approval(
                    pending.approval_request_id.expect("pending approval"),
                    "approve".into(),
                    "once".into(),
                )
                .await;
            if revoked {
                assert!(result
                    .unwrap_err()
                    .chain()
                    .any(|cause| cause.to_string() == "interaction.model_profile_unavailable"));
                assert_eq!(model.requests.load(Ordering::SeqCst), 1);
            } else {
                result?;
                assert_eq!(model.profiled_requests.load(Ordering::SeqCst), 2);
            }
        }
        Ok(())
    }

    #[tokio::test]
    async fn approval_replay_projection_ignores_a_later_skipped_record() -> Result<()> {
        use uuid::Uuid;
        use zen_agent_adapters::SqliteRuntimeStateStore;
        use zen_agent_domain::{
            ApprovalTtlPolicy, TaskId, ToolCallId, ToolCallLifecycleState, ToolCallRecord,
        };
        use zen_agent_ports::ToolCallStorePort;

        let dir = tempfile::tempdir()?;
        let db = dir.path().join("app.db");
        let store = SqliteRuntimeStateStore::connect_v0200_fenced(
            &db,
            ApprovalTtlPolicy::new(600, 28800, 86400)?,
        )
        .await?;
        let app = crate::RuntimeBuilder::sqlite_defaults()
            .with_database_url(format!("sqlite://{}", db.display()))
            .with_workspace_root(dir.path().join("workspace"))
            .with_sqlite_runtime_state_store(store.clone())
            .build_with_chat_model(ApprovalModel::default())
            .await?;
        let session = app.session().start_session().await?;
        let waiting = app
            .session()
            .submit_prompt(
                session.session_id.clone(),
                "please request approval to echo hello".into(),
            )
            .await?;
        // Created-at order can differ from the order in which calls were
        // approved. A terminal skipped record is never an execution result.
        let later = time::OffsetDateTime::now_utc() + time::Duration::hours(1);
        let skipped = ToolCallId(Uuid::new_v4());
        store.create_tool_call(ToolCallRecord {
            tool_call_id: skipped.clone(),
            task_id: TaskId(Uuid::parse_str(&waiting.task_id)?),
            session_id: SessionId(Uuid::parse_str(&session.session_id)?),
            tool_name: "legacy.echo".to_owned(),
            input_json: "{}".to_owned(),
            lifecycle_state: ToolCallLifecycleState::Denied,
            output_json: Some(r#"{"status":"skipped","reason_code":"approval.batch_skipped","provider_tool_call_id":"skip"}"#.to_owned()),
            created_at: later,
            updated_at: later,
        }).await?;
        app.task()
            .respond_approval(
                waiting.approval_request_id.expect("pending approval"),
                "approve".into(),
                "ok".into(),
            )
            .await?;
        let transcript = app
            .session()
            .get_session_transcript(session.session_id)
            .await?;
        assert!(transcript
            .items
            .iter()
            .any(|item| item.text == "approved-tool-finished: hello"));
        assert!(app
            .architecture()
            .get_tool_output_projection(&skipped.0.to_string())
            .await?
            .is_none());
        Ok(())
    }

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
