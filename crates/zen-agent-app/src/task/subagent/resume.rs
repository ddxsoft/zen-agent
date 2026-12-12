use anyhow::{ensure, Context, Result};
use time::OffsetDateTime;
use tokio_util::sync::CancellationToken;
use zen_agent_domain::{ApprovalSource, ModelMessage, SessionRecord, TaskRecord};
use zen_agent_ports::{DelegationParent, ResearchResumeLease, ResearchRunKey};

use crate::{
    app::{
        composition::RuntimeArchitecture,
        core_types::PromptExecutionMode,
        services::model_turn_loop::{ModelTurnLoopInput, ModelTurnLoopService},
    },
    retrieval::research_run::run_key_for_turn,
    session::{
        api::SubmitPromptResult,
        cancellation::{TurnExecutionContext, TurnKey},
        context_planning::{
            candidate::disabled_seed_for_messages, estimator::CharFallbackContextUnitEstimator,
        },
    },
    ZenAgentApp,
};

pub(crate) fn resume_tool(name: &str) -> bool {
    matches!(name, "native.agent.list" | "native.agent.result")
}

impl ZenAgentApp {
    pub async fn execute_research_resume(
        &self,
        lease: ResearchResumeLease,
        stopping: CancellationToken,
    ) -> Result<SubmitPromptResult> {
        let runtime = self.architecture();
        let now_us = i64::try_from(OffsetDateTime::now_utc().unix_timestamp_nanos() / 1000)?;
        let remaining = std::time::Duration::from_micros(
            lease.lease_until_us.saturating_sub(now_us).max(0) as u64,
        );
        ensure!(
            !remaining.is_zero() && !stopping.is_cancelled(),
            "subagent.stale_lease"
        );
        let turn = runtime.turn_cancellations.register(
            TurnKey {
                session_id: lease.session_id.0.to_string(),
                turn_id: lease.turn_id.to_string(),
            },
            lease.task_id.0.to_string(),
        )?;
        let result = tokio::select! {
            biased;
            _ = stopping.cancelled() => Err(anyhow::anyhow!("subagent.disabled")),
            _ = tokio::time::sleep(remaining) => Err(anyhow::anyhow!("subagent.stale_lease")),
            result = runtime.run_research_resume(lease, &turn) => result,
        };
        if !turn.is_cancelled() {
            runtime.turn_cancellations.abandon(&turn);
        }
        result
    }
}

impl RuntimeArchitecture {
    pub(crate) async fn check_research_resume(&self, key: &ResearchRunKey) -> Result<()> {
        let scope = self.parallel_research_scope().await?;
        self.options()
            .subagent_runs
            .as_ref()
            .context("subagent.disabled")?
            .check_research_resume(
                key,
                self.subagent_policy_revision(),
                &scope,
                OffsetDateTime::now_utc(),
            )
            .await
    }

    pub(crate) async fn research_resume_parent(
        &self,
        lease: &ResearchResumeLease,
        session: &SessionRecord,
    ) -> Result<DelegationParent> {
        let original = self
            .task_store()
            .get_task(&lease.root_task_id)
            .await?
            .context("subagent.not_found_or_forbidden")?;
        ensure!(
            original.session_id == session.session_id
                && original.workspace_id == session.workspace_id,
            "subagent.not_found_or_forbidden"
        );
        Ok(DelegationParent {
            task_id: original.task_id,
            session_id: session.session_id.clone(),
            turn_id: uuid::Uuid::parse_str(&original.turn_id)?,
            owner_id: session.owner_id.0,
        })
    }

    async fn run_research_resume(
        &self,
        lease: ResearchResumeLease,
        turn: &TurnExecutionContext,
    ) -> Result<SubmitPromptResult> {
        let sessions = self.feedback_sessions();
        let session = sessions
            .get_session(&lease.session_id)
            .await?
            .context("subagent.session_not_found")?;
        let task = self
            .task_store()
            .get_task(&lease.task_id)
            .await?
            .context("subagent.task_not_found")?;
        ensure!(
            task.session_id == lease.session_id
                && task.turn_id == lease.turn_id.to_string()
                && session.owner_id.0 == lease.owner_id
                && task.workspace_id == session.workspace_id,
            "subagent.scope_mismatch"
        );
        turn.bind_delegated_actor(
            &session,
            sessions.restore_execution_actor(&task.task_id).await?,
        )?;
        turn.bind_research_resume(lease)?;
        let key = run_key_for_turn(&session, &task, Some(turn));
        self.tool_service()
            .authorize_execution_context(&session, &task, Some(turn))
            .await?;
        let route_scope = zen_agent_ports::ModelRouteScope {
            session_id: Some(session.session_id.0.to_string()),
            project_id: session.project_id.map(|id| id.0.to_string()),
            profile_id: None,
        };
        zen_agent_ports::with_model_route_scope(
            route_scope,
            self.execute_research_resume_model(session, task, turn, key),
        )
        .await
    }

    async fn execute_research_resume_model(
        &self,
        session: SessionRecord,
        task: TaskRecord,
        turn: &TurnExecutionContext,
        key: ResearchRunKey,
    ) -> Result<SubmitPromptResult> {
        self.check_research_resume(&key).await?;
        turn.checkpoint()?;
        let store = self
            .options()
            .retrieval_state
            .as_ref()
            .and_then(|state| state.run_store.as_ref())
            .context("research.state_unavailable")?;
        store
            .start_research_run(&key, OffsetDateTime::now_utc())
            .await?;
        let task = self
            .task_store()
            .get_task(&task.task_id)
            .await?
            .context("subagent.task_not_found")?;
        self.run_research_resume_model(session, task, turn).await
    }

    async fn run_research_resume_model(
        &self,
        session: SessionRecord,
        task: TaskRecord,
        turn: &TurnExecutionContext,
    ) -> Result<SubmitPromptResult> {
        let messages = vec![ModelMessage::user(task.input_text.clone())];
        let context_planning_seed =
            disabled_seed_for_messages(&messages, &CharFallbackContextUnitEstimator);
        ModelTurnLoopService::execute_model_turn_loop(
            self,
            ModelTurnLoopInput {
                turn_context: turn.clone(),
                session,
                executing_task: task,
                messages,
                next_sequence_no: 1,
                prompt_mode: PromptExecutionMode::Normal,
                initial_completion: None,
                approval_source: ApprovalSource::AcpV0150FailClosed,
                max_model_tool_turns: zen_agent_domain::ResearchBudget::PARENT.model_steps as usize,
                unknown_or_invisible_reject_count: 0,
                context_planning_seed,
                context_evidence_base: None,
            },
            &mut Vec::new(),
        )
        .await
    }
}
