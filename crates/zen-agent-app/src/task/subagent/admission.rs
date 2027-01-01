use anyhow::Result;
use uuid::Uuid;
use zen_agent_domain::{SessionRecord, TaskId};
use zen_agent_ports::DelegationParent;

use crate::{app::composition::RuntimeArchitecture, session::cancellation::TurnExecutionContext};

impl RuntimeArchitecture {
    pub(crate) fn ensure_parallel_research_qualified(&self) -> Result<()> {
        let config = &self.options().subagents;
        anyhow::ensure!(
            config.enabled
                && config.research_enabled
                && config.max_running == 2
                && config.max_children >= 2
                && self.options().subagent_runs.is_some(),
            "subagent.disabled"
        );
        let web = self
            .options()
            .web_retrieval
            .as_ref()
            .and_then(|runtime| runtime.snapshot())
            .ok_or_else(|| anyhow::anyhow!("web.setup_needed"))?;
        anyhow::ensure!(
            web.config.profile().enabled
                && web.config.profile().research_workflow_enabled
                && web.config.profile().provider == "tavily"
                && web.config.profile().search_routing.is_none()
                && web.research_snapshot_stable,
            "web.provider_qualification_required"
        );
        anyhow::ensure!(
            self.options()
                .retrieval_state
                .as_ref()
                .is_some_and(|s| s.run_store.is_some()),
            "research.state_unavailable"
        );
        let model = self.chat_model();
        let route = model.primary_route();
        anyhow::ensure!(
            model.supports_bounded_attempts()
                && route.supports_tools
                && route.max_context_units.is_some_and(|n| n > 0),
            "subagent.model_route_unavailable"
        );
        Ok(())
    }

    pub(crate) async fn parallel_research_scope(
        &self,
    ) -> Result<zen_agent_domain::DelegatedResearchScope> {
        let route = self.chat_model().primary_route();
        let fingerprint = self.chat_model().research_route_fingerprint()?;
        self.parallel_scope_for_route(&route, fingerprint.as_deref())
            .await
    }

    pub(crate) async fn parallel_scope_for_route(
        &self,
        route: &zen_agent_ports::ModelRouteDescriptor,
        fingerprint: Option<&str>,
    ) -> Result<zen_agent_domain::DelegatedResearchScope> {
        self.ensure_parallel_research_qualified()?;
        let web = self
            .options()
            .web_retrieval
            .as_ref()
            .and_then(|runtime| runtime.snapshot())
            .expect("qualified web");
        let digest = crate::retrieval::admission::WebAdmission::new(
            Some(web.config.profile().clone()),
            web.credentials.clone(),
        )
        .fixed_tavily_configuration_digest()
        .await?;
        self.chat_model()
            .validate_resume_route()
            .await
            .map_err(|_| anyhow::anyhow!("subagent.model_route_unavailable"))?;
        Ok(zen_agent_domain::DelegatedResearchScope {
            web_config_digest: digest,
            research_digest: crate::retrieval::research_run::parallel_research_digest(
                route,
                fingerprint,
            )?,
            include_domains: vec![],
            exclude_domains: vec![],
            allow_advanced: false,
        })
    }

    pub(crate) async fn check_delegated_research(
        &self,
        store: &dyn zen_agent_ports::SubagentRunStorePort,
        lease: &zen_agent_ports::ChildLease,
    ) -> Result<zen_agent_domain::DelegatedResearchScope> {
        let current = self.parallel_research_scope().await?;
        let approved = store
            .check_research_credential(
                lease,
                &zen_agent_ports::ResearchCredentialCheck {
                    policy_digest: self.subagent_policy_revision().to_owned(),
                    web_config_digest: current.web_config_digest,
                    domains: Vec::new(),
                    advanced: false,
                    now: time::OffsetDateTime::now_utc(),
                },
            )
            .await?;
        anyhow::ensure!(
            approved.research_digest == current.research_digest,
            "subagent.research_scope_changed"
        );
        Ok(approved)
    }

    pub(crate) fn delegated_output_limit(
        &self,
        fallback: Option<usize>,
        ceiling: u32,
    ) -> Result<u32> {
        let requested = self
            .options()
            .team_model_max_output_tokens
            .unwrap_or(crate::team_tokens::DEFAULT_TEAM_MAX_OUTPUT_TOKENS)
            .min(ceiling);
        self.chat_model()
            .effective_output_limit(fallback, Some(requested))?
            .filter(|cap| (1..=requested).contains(cap))
            .ok_or_else(|| anyhow::anyhow!("subagent.model_limit_unavailable"))
    }

    pub(crate) fn parallel_parent_limit(&self) -> Result<zen_agent_domain::SubagentResourceLimit> {
        let input = self
            .chat_model()
            .primary_route()
            .max_context_units
            .filter(|n| *n > 0)
            .ok_or_else(|| anyhow::anyhow!("subagent.model_limit_unavailable"))?;
        let output = self.delegated_output_limit(None, input)?;
        let steps = zen_agent_domain::ResearchBudget::PARENT.model_steps;
        Ok(zen_agent_domain::SubagentResourceLimit {
            model_steps: steps,
            input_tokens: u64::from(input) * u64::from(steps),
            output_tokens: u64::from(output) * u64::from(steps),
        })
    }

    pub(crate) async fn active_subagent_parent(
        &self,
        session: &SessionRecord,
        turn: &TurnExecutionContext,
    ) -> Result<Option<DelegationParent>> {
        if !self.options().subagents.enabled
            || self.options().subagent_runs.is_none()
            || self.plan_mode(&session.session_id).await?
        {
            return Ok(None);
        }
        turn.checkpoint()?;
        let parent = DelegationParent {
            task_id: TaskId(Uuid::parse_str(turn.task_id())?),
            session_id: session.session_id.clone(),
            turn_id: Uuid::parse_str(turn.turn_id())?,
            owner_id: session.owner_id.0,
        };
        let preset = self
            .task_graph_store()
            .active_subagent_parent_preset(&parent, time::OffsetDateTime::now_utc())
            .await?;
        Ok(preset
            .filter(|p| {
                *p != zen_agent_domain::SubagentPreset::WebResearch
                    || self.options().subagents.research_enabled
            })
            .map(|_| parent))
    }
}
