use anyhow::{anyhow, ensure, Result};
use time::{Duration, OffsetDateTime};
use zen_agent_domain::{
    InteractionDecision, InteractionId, InteractionKind, InteractionState, ModelMessage,
    PlanReview, SessionId, SessionRecord, TaskLifecycleState, TaskRecord, TurnInteraction, UserId,
    UserQuestion,
};
use zen_agent_ports::{InteractionClaim, InteractionRecoveryStage, ModelRouteScope};

use crate::{
    app::{
        core_types::PromptExecutionMode,
        services::{
            model_tool_call::ModelToolCallRuntimePort,
            model_turn_loop::{ModelTurnLoopInput, ModelTurnLoopService},
        },
    },
    session::{
        api::TrustedIngressContext,
        cancellation::{TurnExecutionContext, TurnKey, TurnTerminalOutcome},
        context_planning::{
            candidate::disabled_seed_for_messages, estimator::CharFallbackContextUnitEstimator,
        },
    },
};

use super::RuntimeArchitecture;

const LEASE: Duration = Duration::seconds(45);

impl RuntimeArchitecture {
    pub(crate) async fn set_plan_mode(&self, session: &SessionId, enabled: bool) -> Result<()> {
        self.repos
            .core
            .interactions
            .set_plan_mode(session, enabled)
            .await
    }

    pub(crate) async fn plan_mode(&self, session: &SessionId) -> Result<bool> {
        self.repos
            .core
            .interactions
            .plan_mode(session, self.options().plan_mode.default_enabled())
            .await
    }

    pub(crate) async fn interaction_session(
        &self,
        session_id: &SessionId,
        owner: UserId,
    ) -> Result<SessionRecord> {
        let session = if owner == UserId::local_single_user() {
            self.repos
                .core
                .sessions
                .get_session(session_id)
                .await?
                .filter(|session| session.owner_id == owner)
        } else {
            self.repos
                .core
                .sessions
                .get_session_for_owner(&owner, session_id)
                .await?
        };
        session.ok_or_else(|| anyhow!("team.resource.not_found"))
    }

    pub(crate) async fn execution_todo(
        &self,
        session: &SessionId,
        owner: UserId,
    ) -> Result<Option<zen_agent_domain::ExecutionTodo>> {
        self.interaction_session(session, owner).await?;
        self.repos.core.interactions.execution_todo(session).await
    }

    pub(crate) async fn pending_turn_interaction(
        &self,
        session: &SessionId,
        owner: UserId,
    ) -> Result<Option<TurnInteraction>> {
        self.interaction_session(session, owner).await?;
        self.repos
            .core
            .interactions
            .pending_interaction(session, owner)
            .await
    }

    pub(crate) async fn resolve_turn_interaction(
        &self,
        session: &SessionId,
        owner: UserId,
        id: &InteractionId,
        revision: u64,
        decision: InteractionDecision,
    ) -> Result<()> {
        self.interaction_session(session, owner).await?;
        let pending = self
            .repos
            .core
            .interactions
            .get_interaction(session, owner, id)
            .await?
            .ok_or_else(|| anyhow!("team.resource.not_found"))?;
        ensure!(
            pending.state == InteractionState::Pending && pending.revision == revision,
            "interaction.revision_conflict"
        );
        let (state, output) = match pending.kind {
            InteractionKind::Question => {
                decision.for_question(&serde_json::from_value::<UserQuestion>(pending.payload)?)?
            }
            InteractionKind::PlanReview => {
                decision.for_plan(&serde_json::from_value::<PlanReview>(pending.payload)?)?
            }
        };
        self.repos
            .core
            .interactions
            .resolve_interaction(
                session,
                owner,
                id,
                revision,
                state,
                &output,
                OffsetDateTime::now_utc(),
            )
            .await
    }

    pub(crate) async fn resume_one_turn_interaction(&self) -> Result<bool> {
        let now = OffsetDateTime::now_utc();
        let store = &self.repos.core.interactions;
        let Some(claim) = store.claim_interaction(now, now + LEASE).await? else {
            return Ok(false);
        };
        self.resume_claimed_turn_interaction(claim, now).await
    }

    pub(crate) async fn resume_turn_interaction(
        &self,
        session: &SessionId,
        id: &InteractionId,
    ) -> Result<bool> {
        let now = OffsetDateTime::now_utc();
        let store = &self.repos.core.interactions;
        let Some(claim) = store
            .claim_interaction_by_id(session, id, now, now + LEASE)
            .await?
        else {
            return Ok(false);
        };
        self.resume_claimed_turn_interaction(claim, now).await
    }

    async fn resume_claimed_turn_interaction(
        &self,
        claim: InteractionClaim,
        now: OffsetDateTime,
    ) -> Result<bool> {
        let store = &self.repos.core.interactions;
        if claim.stage == InteractionRecoveryStage::ModelStartRecorded {
            store.fail_ambiguous_interaction(&claim, now).await?;
            return Ok(true);
        }
        let binding = &claim.interaction.binding;
        let scope = ModelRouteScope {
            session_id: Some(binding.session_id.0.to_string()),
            project_id: claim.checkpoint.project_id.map(|value| value.0.to_string()),
            profile_id: claim.checkpoint.route.profile_id.clone(),
        };
        zen_agent_ports::with_model_route_scope(scope, self.resume_claim(claim)).await?;
        Ok(true)
    }

    async fn authorize_interaction_resume(
        &self,
        claim: &InteractionClaim,
    ) -> Result<(
        SessionRecord,
        TaskRecord,
        Option<zen_agent_domain::ActorContext>,
    )> {
        let binding = &claim.interaction.binding;
        let session = self
            .interaction_session(&binding.session_id, binding.owner_id)
            .await?;
        ensure!(
            session.workspace_id == binding.workspace_id
                && session.project_id == claim.checkpoint.project_id,
            "interaction.scope_changed"
        );
        let task = self
            .repos
            .core
            .tasks
            .get_task(&binding.task_id)
            .await?
            .ok_or_else(|| anyhow!("interaction.task_binding_conflict"))?;
        ensure!(
            task.session_id == binding.session_id
                && task.turn_id == binding.turn_id
                && task.lifecycle_state == TaskLifecycleState::WaitingInteraction,
            "interaction.task_binding_conflict"
        );
        let actor = if binding.owner_id == UserId::local_single_user() {
            use zen_agent_domain::{ExecutionOrigin, SessionAuthorityRestriction};
            let restriction = self
                .repos
                .core
                .sessions
                .session_authority_restriction(&session.session_id)
                .await?;
            ensure!(
                claim.checkpoint.origin == ExecutionOrigin::LocalInteractive
                    && restriction == SessionAuthorityRestriction::LocalCapable,
                "interaction.scope_changed"
            );
            None
        } else {
            let team = self
                .options()
                .team_stores
                .as_ref()
                .ok_or_else(|| anyhow!("team.execution.denied"))?;
            let user = team
                .identities
                .get_user(&binding.owner_id)
                .await?
                .filter(|user| user.enabled)
                .ok_or_else(|| anyhow!("team.execution.denied"))?;
            Some(zen_agent_domain::ActorContext::from_verified(
                &user,
                claim.checkpoint.origin,
            ))
        };
        self.repos
            .core
            .sessions
            .authorize_execution(&task, actor.as_ref())
            .await?;
        let saved = &claim.checkpoint.route;
        let model = self.chat_model();
        ensure!(
            std::iter::once(model.primary_route())
                .chain(model.fallback_routes())
                .any(|route| {
                    route.supports_tools
                        && saved.matches(&route.route_id, &route.provider, &route.model)
                }),
            "interaction.model_route_unavailable"
        );
        self.chat_model().validate_resume_route().await?;
        Ok((session, task, actor))
    }

    async fn resume_claim(&self, claim: InteractionClaim) -> Result<()> {
        let store = &self.repos.core.interactions;
        let (session, task, actor) = match self.authorize_interaction_resume(&claim).await {
            Ok(authorized) => authorized,
            Err(_) => {
                return store
                    .fail_waiting_interaction(&claim, OffsetDateTime::now_utc())
                    .await
            }
        };
        let key = TurnKey {
            session_id: session.session_id.0.to_string(),
            turn_id: task.turn_id.clone(),
        };
        let turn = self
            .turn_cancellations
            .register(key, task.task_id.0.to_string())?;
        let _recovery_phase =
            turn.enter_phase(crate::session::cancellation::TurnPhase::Continuation)?;
        turn.bind_interactions(
            claim.checkpoint.origin,
            claim.checkpoint.capabilities.clone(),
        );
        if let Some(actor) = actor {
            let ingress = match claim.checkpoint.origin {
                zen_agent_domain::ExecutionOrigin::RemoteSse => TrustedIngressContext::remote_sse(),
                _ => TrustedIngressContext::remote_http(),
            }
            .with_actor(actor)?;
            turn.bind_history_ingress_with_sessions(
                &session,
                &ingress,
                self.repos.core.sessions.as_ref(),
            )
            .await;
        }
        turn.bind_interaction_claim(claim.clone());
        let resume = self.run_interaction_model(&claim, &turn, session, task.clone());
        tokio::pin!(resume);
        let mut heartbeat = tokio::time::interval(std::time::Duration::from_secs(10));
        heartbeat.tick().await;
        let result = loop {
            tokio::select! {
                result = &mut resume => break result,
                _ = heartbeat.tick() => {
                    let now = OffsetDateTime::now_utc();
                    if let Err(error) = store.renew_interaction_claim(&claim, now, now + LEASE).await {
                        turn.quarantine();
                        self.turn_cancellations.abandon(&turn);
                        return Err(error);
                    }
                }
            }
        };
        match result {
            Ok(result) if result.task_lifecycle_state == "WAITING_INTERACTION" => {
                self.turn_cancellations.abandon(&turn);
                Ok(())
            }
            Ok(_) => {
                store
                    .finish_interaction_claim(&claim, OffsetDateTime::now_utc())
                    .await?;
                turn.close_interaction_claim();
                Ok(())
            }
            Err(error) => {
                if turn.is_cancelled() {
                    return Err(error);
                }
                if error.to_string().contains("interaction.lease_lost") {
                    turn.quarantine();
                    self.turn_cancellations.abandon(&turn);
                    return Err(error);
                }
                if !turn.has_terminal_winner() {
                    let current = self.repos.core.tasks.get_task(&task.task_id).await?;
                    if let Some(current) = current.filter(|task| {
                        task.lifecycle_state
                            .can_transition_to(TaskLifecycleState::Failed)
                    }) {
                        if current.lifecycle_state == TaskLifecycleState::WaitingInteraction {
                            store
                                .fail_waiting_interaction(&claim, OffsetDateTime::now_utc())
                                .await?;
                        } else if turn.try_claim_terminal(TurnTerminalOutcome::Failed) {
                            self.fail_model_tool_calls_task(
                                &turn,
                                current,
                                "interaction.resume_failed",
                                &mut Vec::new(),
                            )
                            .await?;
                        }
                    }
                }
                if turn.has_terminal_winner() {
                    store
                        .finish_interaction_claim(&claim, OffsetDateTime::now_utc())
                        .await?;
                }
                if !turn.has_terminal_winner() {
                    self.turn_cancellations.abandon(&turn);
                }
                Err(error)
            }
        }
    }

    async fn run_interaction_model(
        &self,
        claim: &InteractionClaim,
        turn: &TurnExecutionContext,
        session: SessionRecord,
        mut task: TaskRecord,
    ) -> Result<crate::session::api::SubmitPromptResult> {
        let store = &self.repos.core.interactions;
        let saved = &claim.checkpoint;
        let binding = &claim.interaction.binding;
        let batch = saved.batch(claim.interaction.kind, &binding.tool_call_id)?;
        let mut messages = saved.messages.clone();
        let value = store
            .record_interaction_result(claim, OffsetDateTime::now_utc())
            .await?;
        messages.extend(batch.complete(ModelMessage::tool(
            &binding.tool_call_id,
            Some(claim.interaction.kind.tool_name().to_owned()),
            value.to_string(),
        ))?);
        let context_planning_seed =
            disabled_seed_for_messages(&messages, &CharFallbackContextUnitEstimator);
        turn.checkpoint()?;
        store
            .mark_interaction_model_started(claim, OffsetDateTime::now_utc())
            .await?;
        task.lifecycle_state = TaskLifecycleState::Executing;
        let summary = self
            .repos
            .core
            .runtime_events
            .summarize_session_events(&session.session_id)
            .await?;
        ModelTurnLoopService::execute_model_turn_loop(
            self,
            ModelTurnLoopInput {
                turn_context: turn.clone(),
                session,
                executing_task: task,
                messages,
                next_sequence_no: saved
                    .next_event_sequence
                    .max(summary.last_sequence_no.unwrap_or(0) + 1),
                prompt_mode: match saved.prompt_mode {
                    zen_agent_domain::InteractionPromptMode::Normal => PromptExecutionMode::Normal,
                },
                initial_completion: None,
                approval_source: saved.approval_source,
                max_model_tool_turns: saved.remaining_model_steps,
                unknown_or_invisible_reject_count: saved.unknown_or_invisible_reject_count,
                context_planning_seed,
                context_evidence_base: None,
            },
            &mut Vec::new(),
        )
        .await
    }
}
