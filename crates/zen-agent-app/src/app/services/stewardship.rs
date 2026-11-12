use std::sync::Arc;

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_domain::{
    normalize_schedule_timezone, AutonomyLevel, DelegationScope, ExperienceRecordId, FollowUpTask,
    FollowUpTaskId, FollowUpTaskState, GoalMemoryLink, GoalMemoryLinkKind, LearningIntent,
    MemoryEvidenceChunkId, ProfileFactId, PromptGuardSourceKind, PromptGuardVerdictOutcome,
    RuntimeEventKind, ScheduleIntent, ScheduleIntentId, ScheduleIntentState,
    ScheduleIntentTargetAction, ScheduleMissedRunPolicy, ScheduledAutomationRun,
    ScheduledAutomationRunState, SchedulerGatePolicy, SchedulerGateReason, SessionId,
    SessionLifecycleState, SkillVersionId, StewardshipGoal, StewardshipGoalId, TaskId,
    TaskLifecycleState, WatchTrigger, WatchTriggerId, WatchTriggerKind, WatchTriggerState,
};
use zen_agent_ports::{
    ExperienceRecordStorePort, ProfileFactStorePort, PromptGuardPort, PromptGuardRequest,
    RecurringTriggerOccurrenceReservationOutcome, RecurringTriggerOccurrenceReservationRequest,
    SkillRegistryStorePort, StewardshipStorePort,
};

use crate::{
    app::{
        contracts::{
            AggregatedGoalDiagnosticsInput, AggregatedSessionDiagnosticsInput,
            LearningGoalLinkRecorder, LearningTerminalProjectionPort, MemoryGoalLinkRecorder,
            MemoryGoalReader, RecurringTriggerDiagnostics, ScheduleIntentDiagnostics,
            ScheduledAutomationDiagnostics, SessionMemorySourceOrderingDiagnosticsInput,
            StewardshipAutonomyReader, StewardshipChannelReader, StewardshipDiagnosticsReader,
            StewardshipSessionReader,
        },
        core_types::{PreparedSubmitForSessionInput, PromptExecutionMode},
        services::task::TaskService,
    },
    autonomy::{api::AutonomyDecisionRequest, snapshot::AutonomyDecisionSnapshot},
    build_bootstrap_workspace,
    channel::snapshot::ChannelPromptEvidenceSnapshot,
    memory::workflow::write::sanitize_memory_write_text,
    scheduler::{
        config::{SchedulerRetryConfig, SchedulerWorkerConfig},
        recurrence::{MissedRunAction, RecurrenceCalculator},
    },
    session::{
        api::SubmitPromptResult,
        workflow::{
            prompt_execution::PromptExecutionWorkflow, skill_attachment::SkillAttachmentResolution,
        },
    },
    shared::{parsing::parse_watch_trigger_kind_value, time::format_rfc3339},
    stewardship::{
        api::{
            ActivateScheduleIntentRequest, ActivateScheduleIntentResult,
            CancelRecurringTriggerRequest, CreateFollowUpRequest, CreateScheduleIntentRequest,
            CreateStewardshipGoalRequest, CreateWatchTriggerRequest, DraftFollowUpResumeRequest,
            ExecuteScheduledAutomationRunsRequest, ListUpcomingSchedulesRequest,
            PauseRecurringTriggerRequest, PreviewScheduleRequest, RejectScheduleIntentRequest,
            ResumeRecurringTriggerRequest,
        },
        snapshot::{
            build_follow_up_snapshot, build_goal_memory_link_snapshot,
            build_schedule_intent_snapshot, build_schedule_intent_snapshot_with_trigger_state,
            build_scheduled_automation_run_snapshot, build_stewardship_goal_snapshot,
            build_watch_trigger_snapshot, DraftFollowUpResumeSnapshot, FollowUpSchedulerTickResult,
            FollowUpTaskSnapshot, GoalMemoryLinkSnapshot, ScheduleIntentSnapshot,
            ScheduleRunPreviewSnapshot, ScheduledAutomationRunSnapshot,
            ScheduledAutomationTickResult, StewardshipGoalSnapshot, WatchTriggerSnapshot,
        },
        workflow::schedules::{
            build_scheduled_automation_reservation, execute_configured_scheduled_automation_runs,
            execute_due_scheduled_automation_runs, list_upcoming_schedule_snapshots,
            parse_schedule_intent_text, preview_schedule_snapshot, reject_schedule_intent_snapshot,
            ConfiguredScheduledAutomationRequest, DraftFollowUpResumeHandoff,
            ScheduledAutomationHandoff,
        },
    },
};

struct DraftResumeTriggerEvidence {
    trigger_kind: String,
    trigger_evidence: String,
}

fn build_draft_resume_prompt(
    goal: &StewardshipGoal,
    follow_up: &FollowUpTask,
    trigger: &DraftResumeTriggerEvidence,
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

#[async_trait]
impl StewardshipDiagnosticsReader for StewardshipService {
    async fn read_aggregated_session_diagnostics(
        &self,
        session_id: &SessionId,
        limit: usize,
    ) -> Result<AggregatedSessionDiagnosticsInput> {
        let goals = self
            .deps
            .stewardship
            .list_goals(Some("ACTIVE"), 100)
            .await?;
        for goal in goals {
            let candidate_follow_ups = self
                .deps
                .stewardship
                .list_follow_ups_for_goal(&goal.goal_id, 100)
                .await?;
            if !candidate_follow_ups
                .iter()
                .any(|follow_up| &follow_up.session_id == session_id)
            {
                continue;
            }

            let follow_ups = self
                .deps
                .stewardship
                .list_follow_ups_for_goal(&goal.goal_id, limit)
                .await?;
            let triggers = self
                .deps
                .stewardship
                .list_watch_triggers_for_goal(&goal.goal_id, limit)
                .await?;
            let goal_memory_links = self
                .deps
                .stewardship
                .list_goal_memory_links(&goal.goal_id, limit)
                .await?
                .into_iter()
                .map(build_goal_memory_link_snapshot)
                .collect::<Result<Vec<_>>>()?;

            return Ok(AggregatedSessionDiagnosticsInput {
                active_goal_id: Some(goal.goal_id),
                follow_up_count: follow_ups.len() as u32,
                ready_follow_up_count: follow_ups
                    .iter()
                    .filter(|follow_up| follow_up.state == FollowUpTaskState::Ready)
                    .count() as u32,
                watch_trigger_count: triggers.len() as u32,
                goal_memory_links,
            });
        }

        Ok(AggregatedSessionDiagnosticsInput::default())
    }

    async fn read_aggregated_goal_diagnostics(
        &self,
        goal_id: &StewardshipGoalId,
        limit: usize,
    ) -> Result<AggregatedGoalDiagnosticsInput> {
        let Some(goal) = self.deps.stewardship.get_goal(goal_id).await? else {
            return Err(anyhow!("stewardship goal not found"));
        };
        let follow_ups = self
            .deps
            .stewardship
            .list_follow_ups_for_goal(goal_id, limit)
            .await?;
        let triggers = self
            .deps
            .stewardship
            .list_watch_triggers_for_goal(goal_id, limit)
            .await?;
        let goal_memory_links = self
            .deps
            .stewardship
            .list_goal_memory_links(goal_id, limit)
            .await?
            .into_iter()
            .map(build_goal_memory_link_snapshot)
            .collect::<Result<Vec<_>>>()?;
        let session_id = follow_ups
            .first()
            .map(|follow_up| follow_up.session_id.0.to_string());
        let latest_task_id = goal_memory_links
            .iter()
            .find(|link| link.kind == "TASK")
            .map(|link| link.source_id.clone());

        Ok(AggregatedGoalDiagnosticsInput {
            workspace_id: goal.workspace_id,
            session_id,
            follow_up_count: follow_ups.len() as u32,
            ready_follow_up_count: follow_ups
                .iter()
                .filter(|follow_up| follow_up.state == FollowUpTaskState::Ready)
                .count() as u32,
            watch_trigger_count: triggers.len() as u32,
            goal_memory_links,
            latest_task_id,
        })
    }

    async fn inspect_session_memory_source_ordering(
        &self,
        session_id: &SessionId,
    ) -> Result<SessionMemorySourceOrderingDiagnosticsInput> {
        let active_goal_id = self.active_goal_id_for_session(session_id).await?;
        let source_ordering = if active_goal_id.is_some() {
            "GOAL -> SESSION -> WORKSPACE"
        } else {
            "SESSION"
        }
        .to_owned();

        Ok(SessionMemorySourceOrderingDiagnosticsInput {
            active_goal_id,
            source_ordering,
        })
    }

    async fn inspect_schedule_intent_diagnostics_for_workspace(
        &self,
        workspace_id: &str,
        limit: usize,
    ) -> Result<ScheduleIntentDiagnostics> {
        let intents = self
            .deps
            .stewardship
            .list_schedule_intents(workspace_id, None, limit)
            .await?;
        build_schedule_intent_diagnostics(intents)
    }

    async fn inspect_schedule_intent_diagnostics_for_goal(
        &self,
        goal_id: &StewardshipGoalId,
        limit: usize,
    ) -> Result<ScheduleIntentDiagnostics> {
        let intents = self
            .deps
            .stewardship
            .list_schedule_intents_for_goal(goal_id, limit)
            .await?;
        build_schedule_intent_diagnostics(intents)
    }

    async fn inspect_recurring_trigger_diagnostics_for_goal(
        &self,
        goal_id: &StewardshipGoalId,
        limit: usize,
    ) -> Result<RecurringTriggerDiagnostics> {
        let triggers = self
            .deps
            .stewardship
            .list_watch_triggers_for_goal(goal_id, limit)
            .await?;
        build_recurring_trigger_diagnostics(triggers, OffsetDateTime::now_utc())
    }

    async fn inspect_scheduled_automation_diagnostics_for_goal(
        &self,
        goal_id: &StewardshipGoalId,
        limit: usize,
    ) -> Result<ScheduledAutomationDiagnostics> {
        let runs = self
            .deps
            .stewardship
            .list_scheduled_automation_runs_for_goal(goal_id, limit)
            .await?;
        Ok(build_scheduled_automation_diagnostics(runs))
    }
}

impl StewardshipService {
    async fn active_goal_id_for_session(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<StewardshipGoalId>> {
        Ok(self
            .active_goal_for_session(session_id)
            .await?
            .map(|goal| goal.goal_id))
    }

    pub(crate) async fn active_goal_for_session(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<StewardshipGoal>> {
        let goals = self
            .deps
            .stewardship
            .list_goals(Some("ACTIVE"), 100)
            .await?;
        for goal in goals {
            let follow_ups = self
                .deps
                .stewardship
                .list_follow_ups_for_goal(&goal.goal_id, 100)
                .await?;
            if follow_ups
                .iter()
                .any(|follow_up| &follow_up.session_id == session_id)
            {
                return Ok(Some(goal));
            }
        }

        Ok(None)
    }
}

fn build_schedule_intent_diagnostics(
    intents: Vec<ScheduleIntent>,
) -> Result<ScheduleIntentDiagnostics> {
    let pending_count = intents
        .iter()
        .filter(|intent| {
            matches!(
                intent.state.as_str(),
                "PENDING_REVIEW" | "REVIEW_NEEDED" | "CLARIFICATION_NEEDED"
            )
        })
        .count() as u32;
    let latest = intents.first();
    Ok(ScheduleIntentDiagnostics {
        count: intents.len() as u32,
        pending_count,
        latest_id: latest.map(|intent| intent.schedule_intent_id.0.to_string()),
        latest_state: latest.map(|intent| intent.state.as_str().to_owned()),
        latest_next_due_at: latest
            .map(|intent| format_rfc3339(intent.next_due_at))
            .transpose()?,
        degraded_reason: latest.and_then(|intent| {
            if !intent.blocked_reason.trim().is_empty() {
                Some(intent.blocked_reason.clone())
            } else if !intent.review_note.trim().is_empty()
                && intent.state.as_str() != "PENDING_REVIEW"
            {
                Some(intent.review_note.clone())
            } else {
                None
            }
        }),
    })
}

fn build_recurring_trigger_diagnostics(
    triggers: Vec<WatchTrigger>,
    now: OffsetDateTime,
) -> Result<RecurringTriggerDiagnostics> {
    let recurring = triggers
        .into_iter()
        .filter(|trigger| trigger.is_recurring())
        .collect::<Vec<_>>();
    let due_count = recurring
        .iter()
        .filter(|trigger| {
            trigger.state == WatchTriggerState::Active
                && trigger.due_at.is_some_and(|due_at| due_at <= now)
        })
        .count() as u32;
    let latest = recurring.first();
    Ok(RecurringTriggerDiagnostics {
        count: recurring.len() as u32,
        due_count,
        latest_id: latest.map(|trigger| trigger.watch_trigger_id.0.to_string()),
        latest_next_due_at: latest
            .and_then(|trigger| trigger.next_due_at)
            .map(format_rfc3339)
            .transpose()?,
        latest_last_fired_at: latest
            .and_then(|trigger| trigger.last_fired_at)
            .map(format_rfc3339)
            .transpose()?,
        latest_gate_policy: latest.map(|trigger| trigger.scheduler_gate_policy.as_str().to_owned()),
        latest_gate_reason: latest.and_then(|trigger| {
            trigger
                .scheduler_gate_reason
                .as_ref()
                .map(|reason| reason.as_str().to_owned())
        }),
        degraded_reason: latest.and_then(|trigger| {
            if !trigger.degraded_reason.trim().is_empty() {
                Some(trigger.degraded_reason.clone())
            } else if trigger.scheduler_gate_policy == SchedulerGatePolicy::Paused {
                Some("scheduler gate paused".to_owned())
            } else if trigger.scheduler_gate_policy == SchedulerGatePolicy::Throttled {
                Some("scheduler gate throttled".to_owned())
            } else {
                None
            }
        }),
    })
}

fn build_scheduled_automation_diagnostics(
    runs: Vec<ScheduledAutomationRun>,
) -> ScheduledAutomationDiagnostics {
    let latest = runs.first();
    ScheduledAutomationDiagnostics {
        count: runs.len() as u32,
        latest_run_id: latest.map(|run| run.scheduled_automation_run_id.0.to_string()),
        latest_state: latest.map(|run| run.state.as_str().to_owned()),
        latest_kind: latest.map(|run| run.kind.as_str().to_owned()),
        latest_autonomy_decision_kind: latest.map(|run| run.autonomy_decision_kind.clone()),
        latest_delivery_attempt_id: latest.and_then(|run| run.delivery_attempt_id.clone()),
        latest_tool_call_id: latest.and_then(|run| run.tool_call_id.clone()),
        latest_approval_request_id: latest.and_then(|run| run.approval_request_id.clone()),
        degraded_reason: latest.and_then(|run| {
            if !run.degraded_reason.trim().is_empty() {
                Some(run.degraded_reason.clone())
            } else if !run.blocked_reason.trim().is_empty() {
                Some(run.blocked_reason.clone())
            } else if matches!(
                run.state,
                ScheduledAutomationRunState::Blocked | ScheduledAutomationRunState::Degraded
            ) {
                Some(format!(
                    "scheduled automation {}",
                    run.state.as_str().to_ascii_lowercase()
                ))
            } else {
                None
            }
        }),
    }
}

#[derive(Clone)]
pub(crate) struct StewardshipServiceDeps {
    pub stewardship: Arc<dyn StewardshipStorePort>,
    pub sessions: Arc<dyn StewardshipSessionReader>,
    pub channels: Arc<dyn StewardshipChannelReader>,
    pub autonomy: Arc<dyn StewardshipAutonomyReader>,
    pub prompt_guard: Arc<dyn PromptGuardPort>,
    pub tasks: Arc<TaskService>,
    pub experiences: Arc<dyn ExperienceRecordStorePort + Send + Sync>,
    pub profiles: Arc<dyn ProfileFactStorePort>,
    pub skill_registry: Arc<dyn SkillRegistryStorePort>,
}

#[derive(Clone)]
pub(crate) struct StewardshipService {
    deps: StewardshipServiceDeps,
}

#[async_trait]
pub(crate) trait DraftFollowUpResumeExecutionPort: Send + Sync {
    async fn latest_draft_resume_channel_evidence(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<ChannelPromptEvidenceSnapshot>>;

    async fn find_matching_draft_delegation(
        &self,
        workspace_id: &str,
        goal_id: &StewardshipGoalId,
        channel_adapter_id: Option<&str>,
    ) -> Result<Option<DelegationScope>>;

    async fn decide_draft_resume_autonomy(
        &self,
        request: AutonomyDecisionRequest,
    ) -> Result<AutonomyDecisionSnapshot>;

    async fn execute_draft_resume_prepared_submit(
        &self,
        input: PreparedSubmitForSessionInput,
    ) -> Result<SubmitPromptResult>;

    async fn append_draft_resume_runtime_event(
        &self,
        session_id: &SessionId,
        event_kind: RuntimeEventKind,
        payload_json: String,
    ) -> Result<()>;
}

#[allow(dead_code)]
impl StewardshipService {
    pub(crate) fn new(deps: StewardshipServiceDeps) -> Self {
        Self { deps }
    }

    pub(crate) const fn service_name(&self) -> &'static str {
        "stewardship"
    }

    pub(crate) fn dependency_count(&self) -> usize {
        let _ = (
            &self.deps.stewardship,
            &self.deps.sessions,
            &self.deps.channels,
            &self.deps.autonomy,
            &self.deps.prompt_guard,
            &self.deps.tasks,
            &self.deps.experiences,
            &self.deps.profiles,
            &self.deps.skill_registry,
        );
        9
    }

    pub(crate) async fn create_stewardship_goal(
        &self,
        request: CreateStewardshipGoalRequest,
    ) -> Result<StewardshipGoalSnapshot> {
        let now = OffsetDateTime::now_utc();
        let goal = StewardshipGoal::new(
            StewardshipGoalId(Uuid::new_v4()),
            build_bootstrap_workspace().0,
            request.title,
            request.success_criteria,
            request.stewardship_scope,
            now,
        );
        goal.validate()?;
        build_stewardship_goal_snapshot(self.deps.stewardship.upsert_goal(goal).await?)
    }

    pub(crate) async fn list_stewardship_goals(
        &self,
        state: Option<String>,
        limit: usize,
    ) -> Result<Vec<StewardshipGoalSnapshot>> {
        self.deps
            .stewardship
            .list_goals(state.as_deref(), limit)
            .await?
            .into_iter()
            .map(build_stewardship_goal_snapshot)
            .collect()
    }

    pub(crate) async fn get_stewardship_goal(
        &self,
        goal_id: &str,
    ) -> Result<Option<StewardshipGoalSnapshot>> {
        let goal_id = StewardshipGoalId(Uuid::parse_str(goal_id)?);
        self.deps
            .stewardship
            .get_goal(&goal_id)
            .await?
            .map(build_stewardship_goal_snapshot)
            .transpose()
    }

    pub(crate) async fn list_goal_memory_links(
        &self,
        goal_id: &str,
        limit: usize,
    ) -> Result<Vec<GoalMemoryLinkSnapshot>> {
        let goal_id = StewardshipGoalId(Uuid::parse_str(goal_id)?);
        self.deps
            .stewardship
            .list_goal_memory_links(&goal_id, limit)
            .await?
            .into_iter()
            .map(build_goal_memory_link_snapshot)
            .collect()
    }

    pub(crate) async fn link_task_to_goal_memory(
        &self,
        goal_id: &str,
        task_id: &str,
        source_description: String,
    ) -> Result<GoalMemoryLinkSnapshot> {
        let goal_id = self.require_stewardship_goal(goal_id).await?;
        let task_id = TaskId(Uuid::parse_str(task_id)?);
        if self
            .deps
            .tasks
            .get_task(task_id.0.to_string())
            .await?
            .is_none()
        {
            return Err(anyhow!("task not found"));
        }
        self.record_goal_memory_link_idempotent(
            goal_id,
            GoalMemoryLinkKind::Task,
            task_id.0.to_string(),
            source_description,
            format!("TASK:{}", task_id.0),
            100,
        )
        .await
    }

    pub(crate) async fn link_experience_to_goal_memory(
        &self,
        goal_id: &str,
        experience_id: &str,
        source_description: String,
    ) -> Result<GoalMemoryLinkSnapshot> {
        let goal_id = self.require_stewardship_goal(goal_id).await?;
        let experience_id = ExperienceRecordId(Uuid::parse_str(experience_id)?);
        if self
            .deps
            .experiences
            .get_experience_record(&experience_id)
            .await?
            .is_none()
        {
            return Err(anyhow!("experience record not found"));
        }
        self.record_goal_memory_link_idempotent(
            goal_id,
            GoalMemoryLinkKind::ExperienceRecord,
            experience_id.0.to_string(),
            source_description,
            format!("EXPERIENCE_RECORD:{}", experience_id.0),
            100,
        )
        .await
    }

    pub(crate) async fn link_profile_fact_to_goal_memory(
        &self,
        goal_id: &str,
        profile_fact_id: &str,
        source_description: String,
    ) -> Result<GoalMemoryLinkSnapshot> {
        let goal_id = self.require_stewardship_goal(goal_id).await?;
        let profile_fact_id = ProfileFactId(Uuid::parse_str(profile_fact_id)?);
        if self
            .deps
            .profiles
            .get_profile_fact(&profile_fact_id)
            .await?
            .is_none()
        {
            return Err(anyhow!("profile fact not found"));
        }
        self.record_goal_memory_link_idempotent(
            goal_id,
            GoalMemoryLinkKind::ProfileFact,
            profile_fact_id.0.to_string(),
            source_description,
            format!("PROFILE_FACT:{}", profile_fact_id.0),
            100,
        )
        .await
    }

    pub(crate) async fn link_skill_version_to_goal_memory(
        &self,
        goal_id: &str,
        skill_version_id: &str,
        source_description: String,
    ) -> Result<GoalMemoryLinkSnapshot> {
        let goal_id = self.require_stewardship_goal(goal_id).await?;
        let skill_version_id = SkillVersionId(Uuid::parse_str(skill_version_id)?);
        if self
            .deps
            .skill_registry
            .get_skill_version(&skill_version_id)
            .await?
            .is_none()
        {
            return Err(anyhow!("skill version not found"));
        }
        self.record_goal_memory_link_idempotent(
            goal_id,
            GoalMemoryLinkKind::SkillVersion,
            skill_version_id.0.to_string(),
            source_description,
            format!("SKILL_VERSION:{}", skill_version_id.0),
            100,
        )
        .await
    }

    async fn require_stewardship_goal(&self, goal_id: &str) -> Result<StewardshipGoalId> {
        let goal_id = StewardshipGoalId(Uuid::parse_str(goal_id)?);
        if self.deps.stewardship.get_goal(&goal_id).await?.is_none() {
            return Err(anyhow!("stewardship goal not found"));
        }
        Ok(goal_id)
    }

    pub(crate) async fn close_stewardship_goal(
        &self,
        goal_id: &str,
        reason: String,
    ) -> Result<Option<StewardshipGoalSnapshot>> {
        let goal_id = StewardshipGoalId(Uuid::parse_str(goal_id)?);
        let Some(mut goal) = self.deps.stewardship.get_goal(&goal_id).await? else {
            return Ok(None);
        };
        goal.close(reason, OffsetDateTime::now_utc());
        build_stewardship_goal_snapshot(self.deps.stewardship.upsert_goal(goal).await?).map(Some)
    }

    pub(crate) async fn create_follow_up(
        &self,
        request: CreateFollowUpRequest,
    ) -> Result<FollowUpTaskSnapshot> {
        let goal_id = StewardshipGoalId(Uuid::parse_str(&request.goal_id)?);
        let Some(goal) = self.deps.stewardship.get_goal(&goal_id).await? else {
            return Err(anyhow!("stewardship goal not found"));
        };
        if goal.state.as_str() != "ACTIVE" {
            return Err(anyhow!("stewardship goal is not active"));
        }
        let session_id = SessionId(Uuid::parse_str(&request.session_id)?);
        if self
            .deps
            .sessions
            .get_stewardship_session(&session_id)
            .await?
            .is_none()
        {
            return Err(anyhow!("session not found"));
        }
        let now = OffsetDateTime::now_utc();
        let follow_up = FollowUpTask::new(
            FollowUpTaskId(Uuid::new_v4()),
            goal_id,
            session_id,
            request.action_summary,
            now,
        );
        follow_up.validate()?;
        let follow_up = self.deps.stewardship.upsert_follow_up(follow_up).await?;
        self.record_goal_memory_link_idempotent(
            follow_up.goal_id.clone(),
            GoalMemoryLinkKind::FollowUpTask,
            follow_up.follow_up_task_id.0.to_string(),
            format!(
                "Follow-up task {} created for session {}",
                follow_up.follow_up_task_id.0, follow_up.session_id.0
            ),
            format!("FOLLOW_UP_TASK:{}", follow_up.follow_up_task_id.0),
            80,
        )
        .await?;
        build_follow_up_snapshot(follow_up)
    }

    pub(crate) async fn list_follow_ups_for_goal(
        &self,
        goal_id: &str,
        limit: usize,
    ) -> Result<Vec<FollowUpTaskSnapshot>> {
        let goal_id = StewardshipGoalId(Uuid::parse_str(goal_id)?);
        self.deps
            .stewardship
            .list_follow_ups_for_goal(&goal_id, limit)
            .await?
            .into_iter()
            .map(build_follow_up_snapshot)
            .collect()
    }

    pub(crate) async fn get_follow_up(
        &self,
        follow_up_task_id: &str,
    ) -> Result<Option<FollowUpTaskSnapshot>> {
        let follow_up_task_id = FollowUpTaskId(Uuid::parse_str(follow_up_task_id)?);
        self.deps
            .stewardship
            .get_follow_up(&follow_up_task_id)
            .await?
            .map(build_follow_up_snapshot)
            .transpose()
    }

    pub(crate) async fn cancel_follow_up(
        &self,
        follow_up_task_id: &str,
        reason: String,
    ) -> Result<FollowUpTaskSnapshot> {
        let follow_up_task_id = FollowUpTaskId(Uuid::parse_str(follow_up_task_id)?);
        let Some(mut follow_up) = self
            .deps
            .stewardship
            .get_follow_up(&follow_up_task_id)
            .await?
        else {
            return Err(anyhow!("follow-up task not found"));
        };
        let now = OffsetDateTime::now_utc();
        follow_up.cancel(reason.clone(), now);
        let triggers = self
            .deps
            .stewardship
            .list_watch_triggers_for_goal(&follow_up.goal_id, 100)
            .await?;
        for mut trigger in triggers.into_iter().filter(|trigger| {
            trigger.follow_up_task_id == follow_up_task_id
                && trigger.state == WatchTriggerState::Active
        }) {
            trigger.cancel(reason.clone(), now);
            self.deps.stewardship.upsert_watch_trigger(trigger).await?;
        }
        build_follow_up_snapshot(self.deps.stewardship.upsert_follow_up(follow_up).await?)
    }

    pub(crate) async fn explain_follow_up(&self, follow_up_task_id: &str) -> Result<String> {
        let follow_up_task_id = FollowUpTaskId(Uuid::parse_str(follow_up_task_id)?);
        let Some(follow_up) = self
            .deps
            .stewardship
            .get_follow_up(&follow_up_task_id)
            .await?
        else {
            return Err(anyhow!("follow-up task not found"));
        };
        let Some(goal) = self.deps.stewardship.get_goal(&follow_up.goal_id).await? else {
            return Err(anyhow!("stewardship goal not found"));
        };
        Ok(format!(
            "Goal: {}. Success criteria: {}. Stewardship scope: {}. Follow-up: {}. State: {}.",
            goal.title,
            goal.success_criteria,
            goal.stewardship_scope,
            follow_up.action_summary,
            follow_up.state.as_str()
        ))
    }

    pub(crate) async fn list_ready_follow_ups(
        &self,
        limit: usize,
    ) -> Result<Vec<FollowUpTaskSnapshot>> {
        self.deps
            .stewardship
            .list_ready_follow_ups(limit)
            .await?
            .into_iter()
            .map(build_follow_up_snapshot)
            .collect()
    }

    pub(crate) async fn create_watch_trigger(
        &self,
        request: CreateWatchTriggerRequest,
    ) -> Result<WatchTriggerSnapshot> {
        let goal_id = StewardshipGoalId(Uuid::parse_str(&request.goal_id)?);
        if self.deps.stewardship.get_goal(&goal_id).await?.is_none() {
            return Err(anyhow!("stewardship goal not found"));
        }
        let follow_up_task_id = FollowUpTaskId(Uuid::parse_str(&request.follow_up_task_id)?);
        let Some(follow_up) = self
            .deps
            .stewardship
            .get_follow_up(&follow_up_task_id)
            .await?
        else {
            return Err(anyhow!("follow-up task not found"));
        };
        if follow_up.goal_id != goal_id {
            return Err(anyhow!("follow-up does not belong to stewardship goal"));
        }
        let now = OffsetDateTime::now_utc();
        let trigger = WatchTrigger {
            watch_trigger_id: WatchTriggerId(Uuid::new_v4()),
            goal_id,
            follow_up_task_id,
            kind: parse_watch_trigger_kind_value(&request.kind)?,
            state: WatchTriggerState::Active,
            due_at: request.due_at,
            origin_schedule_intent_id: None,
            recurrence: None,
            timezone: String::new(),
            next_due_at: None,
            last_fired_at: None,
            run_count: 0,
            failure_count: 0,
            scheduler_gate_policy: SchedulerGatePolicy::Normal,
            scheduler_gate_reason: None,
            pause_reason: String::new(),
            degraded_reason: String::new(),
            channel_adapter_id: request.channel_adapter_id.unwrap_or_default(),
            external_thread_id: request.external_thread_id.unwrap_or_default(),
            task_id: request
                .task_id
                .as_deref()
                .map(Uuid::parse_str)
                .transpose()?
                .map(TaskId),
            fire_reason: String::new(),
            cancel_reason: String::new(),
            created_at: now,
            updated_at: now,
        };
        trigger.validate()?;
        build_watch_trigger_snapshot(self.deps.stewardship.upsert_watch_trigger(trigger).await?)
    }

    pub(crate) async fn list_watch_triggers_for_goal(
        &self,
        goal_id: &str,
        limit: usize,
    ) -> Result<Vec<WatchTriggerSnapshot>> {
        let goal_id = StewardshipGoalId(Uuid::parse_str(goal_id)?);
        self.deps
            .stewardship
            .list_watch_triggers_for_goal(&goal_id, limit)
            .await?
            .into_iter()
            .map(build_watch_trigger_snapshot)
            .collect()
    }

    pub(crate) async fn get_watch_trigger(
        &self,
        watch_trigger_id: &str,
    ) -> Result<Option<WatchTriggerSnapshot>> {
        let watch_trigger_id = WatchTriggerId(Uuid::parse_str(watch_trigger_id)?);
        self.deps
            .stewardship
            .get_watch_trigger(&watch_trigger_id)
            .await?
            .map(build_watch_trigger_snapshot)
            .transpose()
    }

    pub(crate) async fn list_schedule_intents(
        &self,
        workspace_id: &str,
        state: Option<String>,
        limit: usize,
    ) -> Result<Vec<ScheduleIntentSnapshot>> {
        self.deps
            .stewardship
            .list_schedule_intents(workspace_id, state.as_deref(), limit)
            .await?
            .into_iter()
            .map(build_schedule_intent_snapshot)
            .collect()
    }

    pub(crate) async fn get_schedule_intent(
        &self,
        schedule_intent_id: &str,
    ) -> Result<Option<ScheduleIntentSnapshot>> {
        let schedule_intent_id =
            zen_agent_domain::ScheduleIntentId(Uuid::parse_str(schedule_intent_id)?);
        self.deps
            .stewardship
            .get_schedule_intent(&schedule_intent_id)
            .await?
            .map(build_schedule_intent_snapshot)
            .transpose()
    }

    pub(crate) async fn preview_schedule(
        &self,
        request: PreviewScheduleRequest,
    ) -> Result<Option<ScheduleRunPreviewSnapshot>> {
        preview_schedule_snapshot(self.deps.stewardship.as_ref(), request).await
    }

    pub(crate) async fn list_upcoming_schedules(
        &self,
        request: ListUpcomingSchedulesRequest,
    ) -> Result<Vec<ScheduleRunPreviewSnapshot>> {
        list_upcoming_schedule_snapshots(self.deps.stewardship.as_ref(), request).await
    }

    pub(crate) async fn cancel_schedule_intent(
        &self,
        schedule_intent_id: &str,
        reason: String,
    ) -> Result<Option<ScheduleIntentSnapshot>> {
        let schedule_intent_id =
            zen_agent_domain::ScheduleIntentId(Uuid::parse_str(schedule_intent_id)?);
        let Some(mut intent) = self
            .deps
            .stewardship
            .get_schedule_intent(&schedule_intent_id)
            .await?
        else {
            return Ok(None);
        };
        intent.cancel(reason, OffsetDateTime::now_utc());
        build_schedule_intent_snapshot(self.deps.stewardship.upsert_schedule_intent(intent).await?)
            .map(Some)
    }

    pub(crate) async fn approve_schedule_intent(
        &self,
        schedule_intent_id: &str,
        note: String,
    ) -> Result<Option<ScheduleIntentSnapshot>> {
        let schedule_intent_id =
            zen_agent_domain::ScheduleIntentId(Uuid::parse_str(schedule_intent_id)?);
        let Some(mut intent) = self
            .deps
            .stewardship
            .get_schedule_intent(&schedule_intent_id)
            .await?
        else {
            return Ok(None);
        };
        intent.approve(note, OffsetDateTime::now_utc());
        build_schedule_intent_snapshot(self.deps.stewardship.upsert_schedule_intent(intent).await?)
            .map(Some)
    }

    pub(crate) async fn reject_schedule_intent(
        &self,
        request: RejectScheduleIntentRequest,
    ) -> Result<Option<ScheduleIntentSnapshot>> {
        reject_schedule_intent_snapshot(
            self.deps.stewardship.as_ref(),
            request,
            OffsetDateTime::now_utc(),
        )
        .await
    }

    pub(crate) async fn pause_recurring_trigger(
        &self,
        request: PauseRecurringTriggerRequest,
    ) -> Result<Option<WatchTriggerSnapshot>> {
        let watch_trigger_id = WatchTriggerId(Uuid::parse_str(&request.watch_trigger_id)?);
        let Some(mut trigger) = self
            .deps
            .stewardship
            .get_watch_trigger(&watch_trigger_id)
            .await?
        else {
            return Ok(None);
        };
        if !trigger.is_recurring() {
            return Err(anyhow!("watch trigger is not recurring"));
        }
        trigger.pause(request.reason.clone(), OffsetDateTime::now_utc());
        let trigger = self.deps.stewardship.upsert_watch_trigger(trigger).await?;
        self.record_goal_memory_link_idempotent(
            trigger.goal_id.clone(),
            GoalMemoryLinkKind::WatchTrigger,
            trigger.watch_trigger_id.0.to_string(),
            format!(
                "Recurring watch trigger {} paused: {}",
                trigger.watch_trigger_id.0, request.reason
            ),
            format!("WATCH_TRIGGER_PAUSE:{}", trigger.watch_trigger_id.0),
            85,
        )
        .await?;
        build_watch_trigger_snapshot(trigger).map(Some)
    }

    pub(crate) async fn resume_recurring_trigger(
        &self,
        request: ResumeRecurringTriggerRequest,
    ) -> Result<Option<WatchTriggerSnapshot>> {
        let watch_trigger_id = WatchTriggerId(Uuid::parse_str(&request.watch_trigger_id)?);
        let Some(mut trigger) = self
            .deps
            .stewardship
            .get_watch_trigger(&watch_trigger_id)
            .await?
        else {
            return Ok(None);
        };
        if !trigger.is_recurring() {
            return Err(anyhow!("watch trigger is not recurring"));
        }
        trigger.resume(OffsetDateTime::now_utc());
        let trigger = self.deps.stewardship.upsert_watch_trigger(trigger).await?;
        self.record_goal_memory_link_idempotent(
            trigger.goal_id.clone(),
            GoalMemoryLinkKind::WatchTrigger,
            trigger.watch_trigger_id.0.to_string(),
            format!(
                "Recurring watch trigger {} resumed: {}",
                trigger.watch_trigger_id.0, request.reason
            ),
            format!("WATCH_TRIGGER_RESUME:{}", trigger.watch_trigger_id.0),
            85,
        )
        .await?;
        build_watch_trigger_snapshot(trigger).map(Some)
    }

    pub(crate) async fn cancel_recurring_trigger(
        &self,
        request: CancelRecurringTriggerRequest,
    ) -> Result<Option<WatchTriggerSnapshot>> {
        let watch_trigger_id = WatchTriggerId(Uuid::parse_str(&request.watch_trigger_id)?);
        let Some(mut trigger) = self
            .deps
            .stewardship
            .get_watch_trigger(&watch_trigger_id)
            .await?
        else {
            return Ok(None);
        };
        if !trigger.is_recurring() {
            return Err(anyhow!("watch trigger is not recurring"));
        }
        trigger.cancel(request.reason.clone(), OffsetDateTime::now_utc());
        let trigger = self.deps.stewardship.upsert_watch_trigger(trigger).await?;
        self.record_goal_memory_link_idempotent(
            trigger.goal_id.clone(),
            GoalMemoryLinkKind::WatchTrigger,
            trigger.watch_trigger_id.0.to_string(),
            format!(
                "Recurring watch trigger {} canceled: {}",
                trigger.watch_trigger_id.0, request.reason
            ),
            format!("WATCH_TRIGGER_CANCEL:{}", trigger.watch_trigger_id.0),
            85,
        )
        .await?;
        build_watch_trigger_snapshot(trigger).map(Some)
    }

    pub(crate) async fn create_schedule_intent(
        &self,
        request: CreateScheduleIntentRequest,
    ) -> Result<ScheduleIntentSnapshot> {
        let now = OffsetDateTime::now_utc();
        let workspace_id = if request.workspace_id.trim().is_empty() {
            build_bootstrap_workspace().0
        } else {
            request.workspace_id.clone()
        };
        let guard_verdict = self
            .deps
            .prompt_guard
            .evaluate_prompt(PromptGuardRequest {
                workspace_id: workspace_id.clone(),
                session_id: None,
                task_id: None,
                source_kind: zen_agent_domain::PromptGuardSourceKind::ScheduleIntent,
                source_text: request.natural_language.clone(),
            })
            .await?;
        let parsed = parse_schedule_intent_text(&request.natural_language, now);
        let goal_id = request
            .goal_id
            .as_deref()
            .filter(|value| !value.trim().is_empty())
            .map(Uuid::parse_str)
            .transpose()?
            .map(StewardshipGoalId);
        let goal_proposal = if goal_id.is_none() {
            format!("Create goal for schedule intent: {}", parsed.action_summary)
        } else {
            String::new()
        };
        if let Some(goal_id) = &goal_id {
            let Some(goal) = self.deps.stewardship.get_goal(goal_id).await? else {
                return Err(anyhow!("stewardship goal not found"));
            };
            if goal.state.as_str() != "ACTIVE" {
                return Err(anyhow!("stewardship goal is not active"));
            }
        }
        if let Some(channel_id) = request.target_channel_id.as_deref() {
            if !channel_id.trim().is_empty()
                && !self
                    .deps
                    .channels
                    .stewardship_channel_exists(channel_id)
                    .await?
            {
                return Err(anyhow!("target channel not found"));
            }
        }
        let required_autonomy_level = AutonomyLevel::from_str(&request.required_autonomy_level)?;
        let workspace_level = self
            .deps
            .autonomy
            .get_stewardship_autonomy_level(&workspace_id)
            .await?;
        let mut intent = ScheduleIntent::new(
            ScheduleIntentId(Uuid::new_v4()),
            workspace_id,
            goal_id.clone(),
            goal_proposal,
            parsed.action_summary,
            parsed.recurrence,
            parsed.timezone,
            parsed.next_due_at,
            ScheduleIntentTargetAction::DraftReport,
            request
                .target_channel_id
                .filter(|value| !value.trim().is_empty()),
            request.allowed_tools,
            required_autonomy_level.clone(),
            request.natural_language,
            guard_verdict.outcome.as_str(),
            now,
        );
        intent.review_note = parsed.review_note;
        if guard_verdict.outcome != zen_agent_domain::PromptGuardVerdictOutcome::Allow {
            intent.block(
                format!(
                    "prompt guard {}: {}",
                    guard_verdict.outcome.as_str(),
                    guard_verdict.detail
                ),
                now,
            );
        } else if parsed.state == "CLARIFICATION_NEEDED" {
            intent.require_clarification(parsed.ambiguous_reason, now);
        } else if goal_id.is_none() {
            intent.require_review("schedule intent requires explicit goal confirmation", now);
        } else if autonomy_rank(&required_autonomy_level) > autonomy_rank(&workspace_level) {
            intent.require_review(
                format!(
                    "required autonomy {} exceeds workspace autonomy {}",
                    required_autonomy_level.as_str(),
                    workspace_level.as_str()
                ),
                now,
            );
        }
        let persisted = self.deps.stewardship.upsert_schedule_intent(intent).await?;
        if let Some(goal_id) = persisted.goal_id.clone() {
            self.record_goal_memory_link_idempotent(
                goal_id,
                GoalMemoryLinkKind::ScheduleIntent,
                persisted.schedule_intent_id.0.to_string(),
                format!(
                    "Schedule intent {} created with {}",
                    persisted.schedule_intent_id.0,
                    persisted.recurrence.summary()
                ),
                format!("SCHEDULE_INTENT:{}", persisted.schedule_intent_id.0),
                80,
            )
            .await?;
        }
        build_schedule_intent_snapshot(persisted)
    }

    pub(crate) async fn activate_schedule_intent(
        &self,
        request: ActivateScheduleIntentRequest,
    ) -> Result<ActivateScheduleIntentResult> {
        let schedule_intent_id = ScheduleIntentId(Uuid::parse_str(&request.schedule_intent_id)?);
        let Some(intent) = self
            .deps
            .stewardship
            .get_schedule_intent(&schedule_intent_id)
            .await?
        else {
            return Err(anyhow!("schedule intent not found"));
        };
        if intent.state != ScheduleIntentState::Approved {
            return Err(anyhow!("schedule intent is not approved"));
        }
        if intent.review_state.as_str() != "APPROVED" {
            return Err(anyhow!("schedule intent review is not approved"));
        }
        let Some(goal_id) = intent.goal_id.clone() else {
            return Err(anyhow!("approved schedule intent requires goal id"));
        };
        let Some(goal) = self.deps.stewardship.get_goal(&goal_id).await? else {
            return Err(anyhow!("stewardship goal not found"));
        };
        if goal.state.as_str() != "ACTIVE" {
            return Err(anyhow!("stewardship goal is not active"));
        }

        let existing = self
            .deps
            .stewardship
            .list_watch_triggers_for_goal(&goal_id, 100)
            .await?
            .into_iter()
            .find(|trigger| {
                trigger.origin_schedule_intent_id.as_ref() == Some(&schedule_intent_id)
                    && trigger.is_recurring()
                    && trigger.state != WatchTriggerState::Canceled
            });
        if let Some(trigger) = existing {
            return Ok(ActivateScheduleIntentResult {
                schedule_intent: build_schedule_intent_snapshot_with_trigger_state(intent, true)?,
                follow_up_task_id: trigger.follow_up_task_id.0.to_string(),
                watch_trigger_id: trigger.watch_trigger_id.0.to_string(),
                created: false,
            });
        }

        let session = self.deps.sessions.create_stewardship_session().await?;
        let now = OffsetDateTime::now_utc();
        let activation_timezone = normalize_schedule_timezone(&intent.timezone)?;
        let activation_due_at = if intent.next_due_at > now {
            intent.next_due_at
        } else {
            RecurrenceCalculator
                .next_after(&intent.recurrence, &activation_timezone, now)?
                .scheduled_at
        };
        let follow_up = self
            .deps
            .stewardship
            .upsert_follow_up(FollowUpTask::new(
                FollowUpTaskId(Uuid::new_v4()),
                goal_id.clone(),
                session.session_id,
                intent.action_summary.clone(),
                now,
            ))
            .await?;
        let trigger = self
            .deps
            .stewardship
            .upsert_watch_trigger(WatchTrigger::recurring_time_due(
                Uuid::new_v4(),
                goal_id.clone(),
                follow_up.follow_up_task_id.clone(),
                schedule_intent_id.clone(),
                intent.recurrence.clone(),
                activation_timezone,
                activation_due_at,
                now,
            ))
            .await?;
        self.record_goal_memory_link_idempotent(
            goal_id.clone(),
            GoalMemoryLinkKind::ScheduleIntent,
            schedule_intent_id.0.to_string(),
            format!(
                "Schedule intent {} activated by operator: {}",
                schedule_intent_id.0, request.operator_note
            ),
            format!("SCHEDULE_INTENT:{}", schedule_intent_id.0),
            90,
        )
        .await?;
        self.record_goal_memory_link_idempotent(
            goal_id,
            GoalMemoryLinkKind::WatchTrigger,
            trigger.watch_trigger_id.0.to_string(),
            format!(
                "Recurring watch trigger {} created from schedule intent {}",
                trigger.watch_trigger_id.0, schedule_intent_id.0
            ),
            format!("WATCH_TRIGGER:{}", trigger.watch_trigger_id.0),
            90,
        )
        .await?;

        Ok(ActivateScheduleIntentResult {
            schedule_intent: build_schedule_intent_snapshot_with_trigger_state(intent, true)?,
            follow_up_task_id: follow_up.follow_up_task_id.0.to_string(),
            watch_trigger_id: trigger.watch_trigger_id.0.to_string(),
            created: true,
        })
    }

    pub(crate) async fn manual_resume_follow_up(
        &self,
        follow_up_task_id: &str,
        reason: String,
    ) -> Result<FollowUpTaskSnapshot> {
        let follow_up_task_id = FollowUpTaskId(Uuid::parse_str(follow_up_task_id)?);
        let Some(mut follow_up) = self
            .deps
            .stewardship
            .get_follow_up(&follow_up_task_id)
            .await?
        else {
            return Err(anyhow!("follow-up task not found"));
        };
        let now = OffsetDateTime::now_utc();
        let ready_reason = format!("MANUAL resume: {reason}");
        let triggers = self
            .deps
            .stewardship
            .list_watch_triggers_for_goal(&follow_up.goal_id, 100)
            .await?;
        for mut trigger in triggers.into_iter().filter(|trigger| {
            trigger.follow_up_task_id == follow_up_task_id
                && trigger.kind == zen_agent_domain::WatchTriggerKind::Manual
                && trigger.state == WatchTriggerState::Active
        }) {
            trigger.fire(ready_reason.clone(), now);
            self.deps.stewardship.upsert_watch_trigger(trigger).await?;
        }
        follow_up.mark_ready(ready_reason, now);
        let follow_up = self.deps.stewardship.upsert_follow_up(follow_up).await?;
        self.record_goal_memory_link_idempotent(
            follow_up.goal_id.clone(),
            GoalMemoryLinkKind::FollowUpTask,
            follow_up.follow_up_task_id.0.to_string(),
            format!(
                "Follow-up task {} ready for session {}",
                follow_up.follow_up_task_id.0, follow_up.session_id.0
            ),
            format!("FOLLOW_UP_TASK:{}", follow_up.follow_up_task_id.0),
            85,
        )
        .await?;
        build_follow_up_snapshot(follow_up)
    }

    pub(crate) async fn draft_resume_follow_up(
        &self,
        handoff: &dyn DraftFollowUpResumeHandoff,
        request: DraftFollowUpResumeRequest,
    ) -> Result<DraftFollowUpResumeSnapshot> {
        let follow_up_task_id = FollowUpTaskId(Uuid::parse_str(&request.follow_up_task_id)?);
        let Some(follow_up) = self
            .deps
            .stewardship
            .get_follow_up(&follow_up_task_id)
            .await?
        else {
            return Err(anyhow!("follow-up task not found"));
        };
        if follow_up.state != FollowUpTaskState::Ready {
            return Err(anyhow!("follow-up task is not ready"));
        }
        let Some(goal) = self.deps.stewardship.get_goal(&follow_up.goal_id).await? else {
            return Err(anyhow!("stewardship goal not found"));
        };
        if goal.state.as_str() != "ACTIVE" {
            return Err(anyhow!("stewardship goal is not active"));
        }
        handoff.execute_draft_resume(follow_up, goal, request).await
    }

    pub(crate) async fn execute_draft_resume_handoff<E>(
        &self,
        executor: &E,
        follow_up: FollowUpTask,
        goal: StewardshipGoal,
        request: DraftFollowUpResumeRequest,
        reserved_task_id: Option<TaskId>,
    ) -> Result<DraftFollowUpResumeSnapshot>
    where
        E: DraftFollowUpResumeExecutionPort + ?Sized,
    {
        let Some(session) = self
            .deps
            .sessions
            .get_stewardship_session(&follow_up.session_id)
            .await?
        else {
            return Err(anyhow!("source session not found"));
        };
        if session.lifecycle_state == SessionLifecycleState::Interrupted {
            return Err(anyhow!("session interrupted"));
        }

        let channel_evidence = executor
            .latest_draft_resume_channel_evidence(&follow_up.session_id)
            .await?;
        let trigger = self
            .latest_follow_up_trigger_evidence(&follow_up)
            .await?
            .unwrap_or_else(|| DraftResumeTriggerEvidence {
                trigger_kind: "READY".to_owned(),
                trigger_evidence: follow_up.ready_reason.clone(),
            });
        let matching_scope = executor
            .find_matching_draft_delegation(
                &session.workspace_id,
                &follow_up.goal_id,
                channel_evidence
                    .as_ref()
                    .map(|value| value.adapter_id.as_str()),
            )
            .await?;
        let decision = executor
            .decide_draft_resume_autonomy(AutonomyDecisionRequest {
                workspace_id: session.workspace_id.clone(),
                goal_id: Some(goal.goal_id.0.to_string()),
                session_id: Some(session.session_id.0.to_string()),
                action_kind: "DRAFT_RESPONSE".to_owned(),
                channel_adapter_id: channel_evidence
                    .as_ref()
                    .map(|value| value.adapter_id.clone()),
                tool_name: None,
                reason: request.operator_reason.clone(),
            })
            .await?;

        if let Some(task_id) = reserved_task_id.as_ref() {
            if self.deps.tasks.get_task_record(task_id).await?.is_some() {
                return Ok(DraftFollowUpResumeSnapshot {
                    follow_up_task_id: follow_up.follow_up_task_id.0.to_string(),
                    goal_id: goal.goal_id.0.to_string(),
                    source_session_id: follow_up.session_id.0.to_string(),
                    draft_task_id: task_id.0.to_string(),
                    status: "DRAFT_CREATED".to_owned(),
                    autonomy_decision_kind: decision.decision_kind,
                    blocked_reason: String::new(),
                    delegation_scope_id: matching_scope
                        .as_ref()
                        .map(|scope| scope.delegation_scope_id.0.to_string())
                        .unwrap_or_default(),
                    channel_adapter_id: channel_evidence
                        .as_ref()
                        .map(|value| value.adapter_id.clone())
                        .unwrap_or_default(),
                    external_thread_id: channel_evidence
                        .as_ref()
                        .map(|value| value.external_thread_id.clone())
                        .unwrap_or_default(),
                    source_channel_message_id: channel_evidence
                        .as_ref()
                        .map(|value| value.external_message_id.clone())
                        .unwrap_or_default(),
                    trigger_evidence: trigger.trigger_evidence,
                });
            }
        }
        match decision.decision_kind.as_str() {
            "DRAFT_ONLY" | "ALLOWED" => {
                let prompt_text = build_draft_resume_prompt(
                    &goal,
                    &follow_up,
                    &trigger,
                    channel_evidence.as_ref(),
                );
                let guard_verdict = self
                    .deps
                    .prompt_guard
                    .evaluate_prompt(PromptGuardRequest {
                        workspace_id: session.workspace_id.clone(),
                        session_id: Some(session.session_id.0.to_string()),
                        task_id: None,
                        source_kind: PromptGuardSourceKind::ScheduledAutomationPrompt,
                        source_text: prompt_text.clone(),
                    })
                    .await?;
                if guard_verdict.outcome != PromptGuardVerdictOutcome::Allow {
                    let blocked_reason = match guard_verdict.outcome {
                        PromptGuardVerdictOutcome::Review => {
                            format!("prompt guard review required: {}", guard_verdict.detail)
                        }
                        PromptGuardVerdictOutcome::Block => {
                            format!("prompt guard blocked: {}", guard_verdict.detail)
                        }
                        PromptGuardVerdictOutcome::Allow => unreachable!(),
                    };
                    executor
                        .append_draft_resume_runtime_event(
                            &follow_up.session_id,
                            RuntimeEventKind::DraftFollowUpResumeBlocked,
                            serde_json::to_string(
                                &PromptExecutionWorkflow::draft_follow_up_resume_blocked_payload(
                                    follow_up.follow_up_task_id.0.to_string(),
                                    goal.goal_id.0.to_string(),
                                    follow_up.session_id.0.to_string(),
                                    decision.decision_kind.clone(),
                                    blocked_reason.clone(),
                                    trigger.trigger_evidence.clone(),
                                ),
                            )?,
                        )
                        .await?;
                    return Ok(DraftFollowUpResumeSnapshot {
                        follow_up_task_id: follow_up.follow_up_task_id.0.to_string(),
                        goal_id: goal.goal_id.0.to_string(),
                        source_session_id: follow_up.session_id.0.to_string(),
                        draft_task_id: String::new(),
                        status: "BLOCKED".to_owned(),
                        autonomy_decision_kind: decision.decision_kind,
                        blocked_reason,
                        delegation_scope_id: matching_scope
                            .as_ref()
                            .map(|scope| scope.delegation_scope_id.0.to_string())
                            .unwrap_or_default(),
                        channel_adapter_id: channel_evidence
                            .as_ref()
                            .map(|value| value.adapter_id.clone())
                            .unwrap_or_default(),
                        external_thread_id: channel_evidence
                            .as_ref()
                            .map(|value| value.external_thread_id.clone())
                            .unwrap_or_default(),
                        source_channel_message_id: channel_evidence
                            .as_ref()
                            .map(|value| value.external_message_id.clone())
                            .unwrap_or_default(),
                        trigger_evidence: trigger.trigger_evidence,
                    });
                }
                let result = executor
                    .execute_draft_resume_prepared_submit(PreparedSubmitForSessionInput {
                        ingress: crate::session::api::TrustedIngressContext::unclassified(),
                        session,
                        prompt_text,
                        skill_resolution: SkillAttachmentResolution::default(),
                        gateway_ingress: None,
                        channel_evidence: None,
                        prompt_mode: PromptExecutionMode::DraftOnlyNoTools,
                        reserved_task_id: reserved_task_id.clone(),
                    })
                    .await?;

                executor
                    .append_draft_resume_runtime_event(
                        &follow_up.session_id,
                        RuntimeEventKind::DraftFollowUpResumeCreated,
                        serde_json::to_string(
                            &PromptExecutionWorkflow::draft_follow_up_resume_created_payload(
                                follow_up.follow_up_task_id.0.to_string(),
                                goal.goal_id.0.to_string(),
                                follow_up.session_id.0.to_string(),
                                result.task_id.clone(),
                                trigger.trigger_kind.clone(),
                                trigger.trigger_evidence.clone(),
                                decision.decision_kind.clone(),
                                matching_scope
                                    .as_ref()
                                    .map(|scope| scope.delegation_scope_id.0.to_string()),
                                channel_evidence
                                    .as_ref()
                                    .map(|value| value.adapter_id.clone()),
                                channel_evidence
                                    .as_ref()
                                    .map(|value| value.external_thread_id.clone()),
                                channel_evidence
                                    .as_ref()
                                    .map(|value| value.external_message_id.clone()),
                            ),
                        )?,
                    )
                    .await?;
                self.record_goal_memory_link(
                    follow_up.goal_id.clone(),
                    GoalMemoryLinkKind::FollowUpTask,
                    follow_up.follow_up_task_id.0.to_string(),
                    format!(
                        "Follow-up task {} produced draft task {}",
                        follow_up.follow_up_task_id.0, result.task_id
                    ),
                    format!("FOLLOW_UP_TASK:{}", follow_up.follow_up_task_id.0),
                    90,
                )
                .await?;
                let draft_task_id = Uuid::parse_str(&result.task_id)?;
                self.record_goal_memory_link(
                    follow_up.goal_id.clone(),
                    GoalMemoryLinkKind::Task,
                    draft_task_id.to_string(),
                    format!(
                        "Draft task {} created from follow-up {}",
                        result.task_id, follow_up.follow_up_task_id.0
                    ),
                    format!("TASK:{draft_task_id}"),
                    90,
                )
                .await?;

                Ok(DraftFollowUpResumeSnapshot {
                    follow_up_task_id: follow_up.follow_up_task_id.0.to_string(),
                    goal_id: goal.goal_id.0.to_string(),
                    source_session_id: follow_up.session_id.0.to_string(),
                    draft_task_id: result.task_id,
                    status: "DRAFT_CREATED".to_owned(),
                    autonomy_decision_kind: decision.decision_kind,
                    blocked_reason: String::new(),
                    delegation_scope_id: matching_scope
                        .map(|scope| scope.delegation_scope_id.0.to_string())
                        .unwrap_or_default(),
                    channel_adapter_id: channel_evidence
                        .as_ref()
                        .map(|value| value.adapter_id.clone())
                        .unwrap_or_default(),
                    external_thread_id: channel_evidence
                        .as_ref()
                        .map(|value| value.external_thread_id.clone())
                        .unwrap_or_default(),
                    source_channel_message_id: channel_evidence
                        .as_ref()
                        .map(|value| value.external_message_id.clone())
                        .unwrap_or_default(),
                    trigger_evidence: trigger.trigger_evidence,
                })
            }
            "REQUIRES_APPROVAL" => {
                executor
                    .append_draft_resume_runtime_event(
                        &follow_up.session_id,
                        RuntimeEventKind::DraftFollowUpResumeApprovalEscalated,
                        serde_json::to_string(
                            &PromptExecutionWorkflow::draft_follow_up_resume_approval_escalated_payload(
                                follow_up.follow_up_task_id.0.to_string(),
                                goal.goal_id.0.to_string(),
                                follow_up.session_id.0.to_string(),
                                decision.decision_kind.clone(),
                                decision.reason.clone(),
                                trigger.trigger_evidence.clone(),
                            ),
                        )?,
                    )
                    .await?;
                Ok(DraftFollowUpResumeSnapshot {
                    follow_up_task_id: follow_up.follow_up_task_id.0.to_string(),
                    goal_id: goal.goal_id.0.to_string(),
                    source_session_id: follow_up.session_id.0.to_string(),
                    draft_task_id: String::new(),
                    status: "REQUIRES_APPROVAL".to_owned(),
                    autonomy_decision_kind: decision.decision_kind,
                    blocked_reason: decision.reason,
                    delegation_scope_id: matching_scope
                        .map(|scope| scope.delegation_scope_id.0.to_string())
                        .unwrap_or_default(),
                    channel_adapter_id: channel_evidence
                        .as_ref()
                        .map(|value| value.adapter_id.clone())
                        .unwrap_or_default(),
                    external_thread_id: channel_evidence
                        .as_ref()
                        .map(|value| value.external_thread_id.clone())
                        .unwrap_or_default(),
                    source_channel_message_id: channel_evidence
                        .as_ref()
                        .map(|value| value.external_message_id.clone())
                        .unwrap_or_default(),
                    trigger_evidence: trigger.trigger_evidence,
                })
            }
            _ => {
                executor
                    .append_draft_resume_runtime_event(
                        &follow_up.session_id,
                        RuntimeEventKind::DraftFollowUpResumeBlocked,
                        serde_json::to_string(
                            &PromptExecutionWorkflow::draft_follow_up_resume_blocked_payload(
                                follow_up.follow_up_task_id.0.to_string(),
                                goal.goal_id.0.to_string(),
                                follow_up.session_id.0.to_string(),
                                decision.decision_kind.clone(),
                                decision.reason.clone(),
                                trigger.trigger_evidence.clone(),
                            ),
                        )?,
                    )
                    .await?;
                Ok(DraftFollowUpResumeSnapshot {
                    follow_up_task_id: follow_up.follow_up_task_id.0.to_string(),
                    goal_id: goal.goal_id.0.to_string(),
                    source_session_id: follow_up.session_id.0.to_string(),
                    draft_task_id: String::new(),
                    status: "BLOCKED".to_owned(),
                    autonomy_decision_kind: decision.decision_kind,
                    blocked_reason: decision.reason,
                    delegation_scope_id: matching_scope
                        .map(|scope| scope.delegation_scope_id.0.to_string())
                        .unwrap_or_default(),
                    channel_adapter_id: channel_evidence
                        .as_ref()
                        .map(|value| value.adapter_id.clone())
                        .unwrap_or_default(),
                    external_thread_id: channel_evidence
                        .as_ref()
                        .map(|value| value.external_thread_id.clone())
                        .unwrap_or_default(),
                    source_channel_message_id: channel_evidence
                        .as_ref()
                        .map(|value| value.external_message_id.clone())
                        .unwrap_or_default(),
                    trigger_evidence: trigger.trigger_evidence,
                })
            }
        }
    }

    async fn latest_follow_up_trigger_evidence(
        &self,
        follow_up: &FollowUpTask,
    ) -> Result<Option<DraftResumeTriggerEvidence>> {
        let triggers = self
            .deps
            .stewardship
            .list_watch_triggers_for_goal(&follow_up.goal_id, 100)
            .await?;
        Ok(triggers
            .into_iter()
            .filter(|trigger| trigger.follow_up_task_id == follow_up.follow_up_task_id)
            .max_by_key(|trigger| trigger.updated_at)
            .map(|trigger| DraftResumeTriggerEvidence {
                trigger_kind: trigger.kind.as_str().to_owned(),
                trigger_evidence: if !trigger.fire_reason.is_empty() {
                    trigger.fire_reason
                } else {
                    follow_up.ready_reason.clone()
                },
            }))
    }

    pub(crate) async fn evaluate_follow_up_triggers(
        &self,
        now: OffsetDateTime,
        limit: usize,
    ) -> Result<FollowUpSchedulerTickResult> {
        let triggers = self
            .deps
            .stewardship
            .list_active_watch_triggers_due_before(now, limit)
            .await?;
        let mut fired_trigger_count = 0;
        let mut ready_follow_up_count = 0;
        let mut rescheduled_trigger_count = 0;
        let mut skipped_trigger_count = 0;
        let mut gated_trigger_count = 0;
        let mut degraded_trigger_count = 0;
        for mut trigger in triggers {
            if trigger.kind != WatchTriggerKind::Time || trigger.due_at.is_none_or(|due| due > now)
            {
                continue;
            }
            if trigger.is_recurring() {
                match trigger.scheduler_gate_policy {
                    SchedulerGatePolicy::Paused => {
                        trigger.mark_gate_delayed(
                            SchedulerGatePolicy::Paused,
                            trigger
                                .scheduler_gate_reason
                                .clone()
                                .unwrap_or(SchedulerGateReason::UserDisabled),
                            "scheduler gate paused recurring trigger",
                            now,
                        );
                        let trigger = self.deps.stewardship.upsert_watch_trigger(trigger).await?;
                        self.record_goal_memory_link_idempotent(
                            trigger.goal_id.clone(),
                            GoalMemoryLinkKind::WatchTrigger,
                            trigger.watch_trigger_id.0.to_string(),
                            format!(
                                "Recurring watch trigger {} skipped by scheduler gate PAUSED",
                                trigger.watch_trigger_id.0
                            ),
                            format!(
                                "WATCH_TRIGGER_GATE:{}:{}:{}",
                                trigger.watch_trigger_id.0,
                                trigger.scheduler_gate_policy.as_str(),
                                format_rfc3339(trigger.updated_at)?
                            ),
                            80,
                        )
                        .await?;
                        skipped_trigger_count += 1;
                        gated_trigger_count += 1;
                        continue;
                    }
                    SchedulerGatePolicy::Throttled => {
                        let delayed_due = now + Duration::minutes(15);
                        trigger.due_at = Some(delayed_due);
                        trigger.next_due_at = Some(delayed_due);
                        trigger.mark_gate_delayed(
                            SchedulerGatePolicy::Throttled,
                            trigger
                                .scheduler_gate_reason
                                .clone()
                                .unwrap_or(SchedulerGateReason::HostPressure),
                            "scheduler gate throttled recurring trigger",
                            now,
                        );
                        let trigger = self.deps.stewardship.upsert_watch_trigger(trigger).await?;
                        self.record_goal_memory_link_idempotent(
                            trigger.goal_id.clone(),
                            GoalMemoryLinkKind::WatchTrigger,
                            trigger.watch_trigger_id.0.to_string(),
                            format!(
                                "Recurring watch trigger {} delayed by scheduler gate THROTTLED",
                                trigger.watch_trigger_id.0
                            ),
                            format!(
                                "WATCH_TRIGGER_GATE:{}:{}:{}",
                                trigger.watch_trigger_id.0,
                                trigger.scheduler_gate_policy.as_str(),
                                format_rfc3339(trigger.updated_at)?
                            ),
                            80,
                        )
                        .await?;
                        skipped_trigger_count += 1;
                        gated_trigger_count += 1;
                        continue;
                    }
                    SchedulerGatePolicy::Aggressive | SchedulerGatePolicy::Normal => {}
                }
            }
            let Some(mut follow_up) = self
                .deps
                .stewardship
                .get_follow_up(&trigger.follow_up_task_id)
                .await?
            else {
                continue;
            };
            if trigger.is_recurring() {
                let Some(recurrence) = trigger.recurrence.clone() else {
                    continue;
                };
                let (missed_run_policy, timezone) = match trigger.origin_schedule_intent_id.as_ref()
                {
                    Some(intent_id) => {
                        match self.deps.stewardship.get_schedule_intent(intent_id).await? {
                            Some(intent) => (intent.missed_run_policy, intent.timezone),
                            None => (
                                ScheduleMissedRunPolicy::RunLatestOnly,
                                trigger.timezone.clone(),
                            ),
                        }
                    }
                    None => (
                        ScheduleMissedRunPolicy::RunLatestOnly,
                        trigger.timezone.clone(),
                    ),
                };
                let due_at = trigger.due_at.unwrap_or(now);
                let evaluation = match RecurrenceCalculator.evaluate_missed_runs(
                    &recurrence,
                    &timezone,
                    due_at,
                    now,
                    missed_run_policy,
                ) {
                    Ok(evaluation) => evaluation,
                    Err(error) => {
                        trigger.failure_count = trigger.failure_count.saturating_add(1);
                        trigger.degraded_reason = error.to_string();
                        let trigger = self.deps.stewardship.upsert_watch_trigger(trigger).await?;
                        self.record_goal_memory_link_idempotent(
                            trigger.goal_id.clone(),
                            GoalMemoryLinkKind::WatchTrigger,
                            trigger.watch_trigger_id.0.to_string(),
                            format!(
                                "Recurring watch trigger {} degraded: {}",
                                trigger.watch_trigger_id.0, trigger.degraded_reason
                            ),
                            format!(
                                "WATCH_TRIGGER_DEGRADED:{}:{}",
                                trigger.watch_trigger_id.0, trigger.failure_count
                            ),
                            70,
                        )
                        .await?;
                        degraded_trigger_count += 1;
                        continue;
                    }
                };
                let missed_run_evidence = format!(
                    "schedule.run.missed policy={} action={} scanned_count={} truncated={}",
                    missed_run_policy.as_str(),
                    evaluation.action.as_str(),
                    evaluation.scanned_count,
                    evaluation.truncated
                );
                match evaluation.action {
                    MissedRunAction::Skip | MissedRunAction::RequireReview => {
                        let expected_run_count = trigger.run_count;
                        let occurrence_due_at = trigger.due_at.unwrap_or(due_at);
                        let schedule_intent = match trigger.origin_schedule_intent_id.as_ref() {
                            Some(intent_id) => {
                                self.deps.stewardship.get_schedule_intent(intent_id).await?
                            }
                            None => None,
                        };
                        trigger.mark_recurring_fired(
                            "recurring TIME trigger missed run advanced",
                            evaluation.next_due_at,
                            now,
                        );
                        if evaluation.action == MissedRunAction::RequireReview {
                            trigger.mark_gate_delayed(
                                SchedulerGatePolicy::Paused,
                                SchedulerGateReason::Unknown,
                                missed_run_evidence.clone(),
                                now,
                            );
                        }
                        trigger.degraded_reason = missed_run_evidence.clone();
                        let mut reservation = build_scheduled_automation_reservation(
                            &trigger,
                            &follow_up,
                            schedule_intent.as_ref(),
                            now,
                        );
                        reservation.kind =
                            zen_agent_domain::ScheduledAutomationRunKind::ObserveOnly;
                        reservation.degraded_reason = missed_run_evidence.clone();
                        match self
                            .deps
                            .stewardship
                            .reserve_recurring_trigger_occurrence(
                                RecurringTriggerOccurrenceReservationRequest {
                                    watch_trigger_id: trigger.watch_trigger_id.clone(),
                                    expected_run_count,
                                    occurrence_due_at,
                                    next_due_at: evaluation.next_due_at,
                                    fired_at: now,
                                    fire_reason: "recurring TIME trigger missed run advanced"
                                        .to_owned(),
                                    degraded_reason: missed_run_evidence.clone(),
                                    reservation,
                                },
                            )
                            .await?
                        {
                            RecurringTriggerOccurrenceReservationOutcome::Reserved { .. } => {
                                rescheduled_trigger_count += 1;
                                skipped_trigger_count += 1;
                                if evaluation.action == MissedRunAction::RequireReview {
                                    gated_trigger_count += 1;
                                }
                            }
                            RecurringTriggerOccurrenceReservationOutcome::Existing { .. }
                            | RecurringTriggerOccurrenceReservationOutcome::StaleTrigger => {
                                skipped_trigger_count += 1;
                            }
                            RecurringTriggerOccurrenceReservationOutcome::NotFound => {
                                degraded_trigger_count += 1;
                            }
                        }
                        continue;
                    }
                    MissedRunAction::None | MissedRunAction::RunLatest => {
                        let expected_run_count = trigger.run_count;
                        let occurrence_due_at = trigger.due_at.unwrap_or(due_at);
                        let schedule_intent = match trigger.origin_schedule_intent_id.as_ref() {
                            Some(intent_id) => {
                                self.deps.stewardship.get_schedule_intent(intent_id).await?
                            }
                            None => None,
                        };
                        trigger.mark_recurring_fired(
                            "recurring TIME trigger fired",
                            evaluation.next_due_at,
                            now,
                        );
                        if evaluation.action == MissedRunAction::RunLatest {
                            trigger.degraded_reason = missed_run_evidence;
                        }
                        let reservation = build_scheduled_automation_reservation(
                            &trigger,
                            &follow_up,
                            schedule_intent.as_ref(),
                            now,
                        );
                        match self
                            .deps
                            .stewardship
                            .reserve_recurring_trigger_occurrence(
                                RecurringTriggerOccurrenceReservationRequest {
                                    watch_trigger_id: trigger.watch_trigger_id.clone(),
                                    expected_run_count,
                                    occurrence_due_at,
                                    next_due_at: evaluation.next_due_at,
                                    fired_at: now,
                                    fire_reason: "recurring TIME trigger fired".to_owned(),
                                    degraded_reason: trigger.degraded_reason.clone(),
                                    reservation,
                                },
                            )
                            .await?
                        {
                            RecurringTriggerOccurrenceReservationOutcome::Reserved {
                                trigger: persisted_trigger,
                                ..
                            } => {
                                follow_up.mark_ready("recurring TIME trigger fired", now);
                                self.deps.stewardship.upsert_follow_up(follow_up).await?;
                                fired_trigger_count += 1;
                                ready_follow_up_count += 1;
                                rescheduled_trigger_count += 1;
                                self.record_goal_memory_link_idempotent(
                                    persisted_trigger.goal_id.clone(),
                                    GoalMemoryLinkKind::WatchTrigger,
                                    persisted_trigger.watch_trigger_id.0.to_string(),
                                    format!(
                                        "Recurring watch trigger {} reserved run {} and rescheduled",
                                        persisted_trigger.watch_trigger_id.0,
                                        persisted_trigger.run_count
                                    ),
                                    format!(
                                        "WATCH_TRIGGER_FIRE:{}:{}",
                                        persisted_trigger.watch_trigger_id.0,
                                        persisted_trigger.run_count
                                    ),
                                    85,
                                )
                                .await?;
                            }
                            RecurringTriggerOccurrenceReservationOutcome::Existing { .. }
                            | RecurringTriggerOccurrenceReservationOutcome::StaleTrigger => {
                                skipped_trigger_count += 1;
                            }
                            RecurringTriggerOccurrenceReservationOutcome::NotFound => {
                                degraded_trigger_count += 1;
                            }
                        }
                        continue;
                    }
                }
            } else {
                trigger.fire("TIME trigger fired", now);
                follow_up.mark_ready("TIME trigger fired", now);
            }
            let persisted_trigger = self.deps.stewardship.upsert_watch_trigger(trigger).await?;
            let follow_up = self.deps.stewardship.upsert_follow_up(follow_up).await?;
            self.record_goal_memory_link_idempotent(
                follow_up.goal_id.clone(),
                GoalMemoryLinkKind::FollowUpTask,
                follow_up.follow_up_task_id.0.to_string(),
                format!(
                    "Follow-up task {} ready from TIME trigger",
                    follow_up.follow_up_task_id.0
                ),
                format!("FOLLOW_UP_TASK:{}", follow_up.follow_up_task_id.0),
                85,
            )
            .await?;
            if persisted_trigger.is_recurring() {
                self.record_goal_memory_link_idempotent(
                    persisted_trigger.goal_id.clone(),
                    GoalMemoryLinkKind::WatchTrigger,
                    persisted_trigger.watch_trigger_id.0.to_string(),
                    format!(
                        "Recurring watch trigger {} fired and rescheduled to {}",
                        persisted_trigger.watch_trigger_id.0,
                        persisted_trigger
                            .next_due_at
                            .map(format_rfc3339)
                            .transpose()?
                            .unwrap_or_default()
                    ),
                    format!(
                        "WATCH_TRIGGER_FIRE:{}:{}",
                        persisted_trigger.watch_trigger_id.0, persisted_trigger.run_count
                    ),
                    85,
                )
                .await?;
                if let Some(next_due_at) = persisted_trigger.next_due_at {
                    self.record_goal_memory_link_idempotent(
                        persisted_trigger.goal_id.clone(),
                        GoalMemoryLinkKind::WatchTrigger,
                        persisted_trigger.watch_trigger_id.0.to_string(),
                        format!(
                            "Recurring watch trigger {} rescheduled",
                            persisted_trigger.watch_trigger_id.0
                        ),
                        format!(
                            "WATCH_TRIGGER_RESCHEDULE:{}:{}",
                            persisted_trigger.watch_trigger_id.0,
                            format_rfc3339(next_due_at)?
                        ),
                        85,
                    )
                    .await?;
                }
            }
            fired_trigger_count += 1;
            ready_follow_up_count += 1;
        }
        Ok(FollowUpSchedulerTickResult {
            fired_trigger_count,
            ready_follow_up_count,
            rescheduled_trigger_count,
            skipped_trigger_count,
            gated_trigger_count,
            degraded_trigger_count,
        })
    }

    pub(crate) async fn fire_channel_message_watch_triggers(
        &self,
        channel_adapter_id: &str,
        external_thread_id: &str,
        external_message_id: &str,
        now: OffsetDateTime,
    ) -> Result<crate::stewardship::api::NonTimeTriggerFireResult> {
        let triggers = self
            .deps
            .stewardship
            .list_active_channel_message_watch_triggers(channel_adapter_id, external_thread_id, 100)
            .await?;
        let fire_reason = format!(
            "CHANNEL_MESSAGE fired: adapter={channel_adapter_id} thread={external_thread_id} message={external_message_id}"
        );
        let conflict_reason = format!(
            "CHANNEL_MESSAGE conflict: duplicate active trigger for thread {external_thread_id}"
        );
        self.fire_non_time_watch_triggers(triggers, fire_reason, conflict_reason, now)
            .await
    }

    pub(crate) async fn fire_task_outcome_watch_triggers(
        &self,
        task_id: &TaskId,
        task_state: &TaskLifecycleState,
        now: OffsetDateTime,
    ) -> Result<crate::stewardship::api::NonTimeTriggerFireResult> {
        if !is_terminal_task_state(task_state) {
            return Ok(crate::stewardship::api::NonTimeTriggerFireResult {
                fired_trigger_count: 0,
                ready_follow_up_count: 0,
                conflict_trigger_count: 0,
            });
        }
        let triggers = self
            .deps
            .stewardship
            .list_active_task_outcome_watch_triggers(task_id, 100)
            .await?;
        let fire_reason = format!(
            "TASK_OUTCOME fired: task_id={} state={}",
            task_id.0,
            task_state.as_str()
        );
        let conflict_reason = format!(
            "TASK_OUTCOME conflict: duplicate active trigger for task {}",
            task_id.0
        );
        self.fire_non_time_watch_triggers(triggers, fire_reason, conflict_reason, now)
            .await
    }

    async fn fire_non_time_watch_triggers(
        &self,
        triggers: Vec<WatchTrigger>,
        fire_reason: String,
        conflict_reason: String,
        now: OffsetDateTime,
    ) -> Result<crate::stewardship::api::NonTimeTriggerFireResult> {
        let mut fired_trigger_count = 0;
        let mut ready_follow_up_count = 0;
        let mut conflict_trigger_count = 0;
        let mut seen_follow_up_ids = std::collections::BTreeSet::new();
        for mut trigger in triggers {
            let follow_up_key = trigger.follow_up_task_id.0;
            if !seen_follow_up_ids.insert(follow_up_key) {
                trigger.cancel(conflict_reason.clone(), now);
                self.deps.stewardship.upsert_watch_trigger(trigger).await?;
                conflict_trigger_count += 1;
                continue;
            }
            let Some(mut follow_up) = self
                .deps
                .stewardship
                .get_follow_up(&trigger.follow_up_task_id)
                .await?
            else {
                continue;
            };
            if follow_up.state.as_str() != "PENDING" {
                trigger.cancel(
                    format!(
                        "{}; follow-up already {}",
                        conflict_reason,
                        follow_up.state.as_str()
                    ),
                    now,
                );
                self.deps.stewardship.upsert_watch_trigger(trigger).await?;
                conflict_trigger_count += 1;
                continue;
            }
            trigger.fire(fire_reason.clone(), now);
            follow_up.mark_ready(fire_reason.clone(), now);
            self.deps.stewardship.upsert_watch_trigger(trigger).await?;
            let follow_up = self.deps.stewardship.upsert_follow_up(follow_up).await?;
            self.record_goal_memory_link_idempotent(
                follow_up.goal_id.clone(),
                GoalMemoryLinkKind::FollowUpTask,
                follow_up.follow_up_task_id.0.to_string(),
                format!(
                    "Follow-up task {} ready from {}",
                    follow_up.follow_up_task_id.0, fire_reason
                ),
                format!("FOLLOW_UP_TASK:{}", follow_up.follow_up_task_id.0),
                85,
            )
            .await?;
            fired_trigger_count += 1;
            ready_follow_up_count += 1;
        }
        Ok(crate::stewardship::api::NonTimeTriggerFireResult {
            fired_trigger_count,
            ready_follow_up_count,
            conflict_trigger_count,
        })
    }

    pub(crate) async fn list_scheduled_automation_runs_for_goal(
        &self,
        goal_id: &str,
        limit: usize,
    ) -> Result<Vec<ScheduledAutomationRunSnapshot>> {
        let goal_id = StewardshipGoalId(Uuid::parse_str(goal_id)?);
        self.deps
            .stewardship
            .list_scheduled_automation_runs_for_goal(&goal_id, limit.clamp(1, 100))
            .await?
            .into_iter()
            .map(build_scheduled_automation_run_snapshot)
            .collect()
    }

    pub(crate) async fn execute_scheduled_automation_runs(
        &self,
        handoff: &dyn ScheduledAutomationHandoff,
        request: ExecuteScheduledAutomationRunsRequest,
    ) -> Result<ScheduledAutomationTickResult> {
        let execution =
            execute_due_scheduled_automation_runs(self.deps.stewardship.as_ref(), handoff, request)
                .await?;
        for run in &execution.runs {
            self.record_goal_memory_link_idempotent(
                run.goal_id.clone(),
                GoalMemoryLinkKind::ScheduledAutomationRun,
                run.scheduled_automation_run_id.0.to_string(),
                format!(
                    "Scheduled automation run {} {} for trigger {} run {}",
                    run.scheduled_automation_run_id.0,
                    run.state.as_str(),
                    run.watch_trigger_id.0,
                    run.trigger_run_count
                ),
                format!("SCHEDULED_AUTOMATION_RUN:{}", run.dedupe_key),
                90,
            )
            .await?;
        }
        let mut result =
            ScheduledAutomationTickResult::from_runs(execution.inspected_count, &execution.runs);
        result.deduped_count = execution.deduped_count;
        result.missed_count = execution.missed_count;
        result.claimed_count = execution.claimed_count;
        result.retry_scheduled_count = execution.retry_scheduled_count;
        result.dead_lettered_count = execution.dead_lettered_count;
        result.recovery_required_count = execution.recovery_required_count;
        result.reconciled_count = execution.reconciled_count;
        result.stale_fence_count = execution.stale_fence_count;
        Ok(result)
    }

    pub(crate) async fn execute_configured_scheduled_automation_runs(
        &self,
        handoff: &dyn ScheduledAutomationHandoff,
        workspace_id: Option<String>,
        holder_id: String,
        now: OffsetDateTime,
        worker: SchedulerWorkerConfig,
        retry: SchedulerRetryConfig,
    ) -> Result<ScheduledAutomationTickResult> {
        let execution = execute_configured_scheduled_automation_runs(
            self.deps.stewardship.as_ref(),
            handoff,
            ConfiguredScheduledAutomationRequest {
                workspace_id,
                holder_id,
                now,
                worker,
                retry,
            },
        )
        .await?;
        for run in &execution.runs {
            self.record_goal_memory_link_idempotent(
                run.goal_id.clone(),
                GoalMemoryLinkKind::ScheduledAutomationRun,
                run.scheduled_automation_run_id.0.to_string(),
                format!(
                    "Scheduled automation run {} {} for trigger {} run {}",
                    run.scheduled_automation_run_id.0,
                    run.state.as_str(),
                    run.watch_trigger_id.0,
                    run.trigger_run_count
                ),
                format!("SCHEDULED_AUTOMATION_RUN:{}", run.dedupe_key),
                90,
            )
            .await?;
        }
        let mut result =
            ScheduledAutomationTickResult::from_runs(execution.inspected_count, &execution.runs);
        result.deduped_count = execution.deduped_count;
        result.missed_count = execution.missed_count;
        result.claimed_count = execution.claimed_count;
        result.retry_scheduled_count = execution.retry_scheduled_count;
        result.dead_lettered_count = execution.dead_lettered_count;
        result.recovery_required_count = execution.recovery_required_count;
        result.reconciled_count = execution.reconciled_count;
        result.stale_fence_count = execution.stale_fence_count;
        Ok(result)
    }
    async fn record_goal_memory_link_idempotent(
        &self,
        goal_id: StewardshipGoalId,
        kind: GoalMemoryLinkKind,
        source_id: String,
        source_description: String,
        dedupe_key: String,
        confidence: u8,
    ) -> Result<GoalMemoryLinkSnapshot> {
        let link = GoalMemoryLink::new(
            Uuid::new_v4(),
            goal_id,
            kind,
            source_id,
            source_description,
            dedupe_key,
            confidence,
            OffsetDateTime::now_utc(),
        );
        link.validate()?;
        build_goal_memory_link_snapshot(self.deps.stewardship.record_goal_memory_link(link).await?)
    }

    pub(crate) async fn record_goal_memory_link(
        &self,
        goal_id: StewardshipGoalId,
        kind: GoalMemoryLinkKind,
        source_id: String,
        source_description: String,
        dedupe_key: String,
        confidence: u8,
    ) -> Result<GoalMemoryLinkSnapshot> {
        self.record_goal_memory_link_idempotent(
            goal_id,
            kind,
            source_id,
            source_description,
            dedupe_key,
            confidence,
        )
        .await
    }
}

fn autonomy_rank(level: &AutonomyLevel) -> u8 {
    match level {
        AutonomyLevel::ObserveOnly => 0,
        AutonomyLevel::DraftOnly => 1,
        AutonomyLevel::AskBeforeAction => 2,
        AutonomyLevel::ScopedAutoAction => 3,
    }
}

fn is_terminal_task_state(state: &TaskLifecycleState) -> bool {
    matches!(
        state,
        TaskLifecycleState::Completed | TaskLifecycleState::Failed | TaskLifecycleState::Canceled
    )
}

#[async_trait]
impl MemoryGoalReader for StewardshipService {
    async fn get_memory_goal(
        &self,
        goal_id: &StewardshipGoalId,
    ) -> Result<Option<StewardshipGoal>> {
        self.deps.stewardship.get_goal(goal_id).await
    }
}

#[async_trait]
impl MemoryGoalLinkRecorder for StewardshipService {
    async fn record_memory_evidence_chunk_link(
        &self,
        goal_id: StewardshipGoalId,
        chunk_id: &MemoryEvidenceChunkId,
        source_description: String,
        dedupe_key: String,
        confidence: u8,
    ) -> Result<GoalMemoryLinkSnapshot> {
        let link = GoalMemoryLink::new(
            Uuid::new_v4(),
            goal_id,
            GoalMemoryLinkKind::MemoryEvidenceChunk,
            chunk_id.0.clone(),
            source_description,
            dedupe_key,
            confidence,
            OffsetDateTime::now_utc(),
        );
        link.validate()?;
        build_goal_memory_link_snapshot(self.deps.stewardship.record_goal_memory_link(link).await?)
    }
}

#[async_trait]
impl LearningGoalLinkRecorder for StewardshipService {
    async fn record_learning_intent_goal_link(&self, intent: &LearningIntent) -> Result<()> {
        let Some(source_goal_id) = intent.source_goal_id.as_deref() else {
            return Ok(());
        };
        let goal_id = StewardshipGoalId(Uuid::parse_str(source_goal_id)?);
        let summary = sanitize_memory_write_text(&format!(
            "Learning intent {} routed as {}",
            intent.learning_intent_id.0,
            intent
                .route_result
                .as_ref()
                .map(|route| route.target.as_str())
                .unwrap_or("UNKNOWN")
        ));
        let source_ref =
            sanitize_memory_write_text(&format!("LEARNING_INTENT:{}", intent.learning_intent_id.0));
        let link = GoalMemoryLink::new(
            Uuid::new_v4(),
            goal_id,
            GoalMemoryLinkKind::LearningIntent,
            intent.learning_intent_id.0,
            summary,
            source_ref,
            intent.confidence,
            OffsetDateTime::now_utc(),
        );
        link.validate()?;
        self.deps.stewardship.record_goal_memory_link(link).await?;
        Ok(())
    }
}

#[async_trait]
impl LearningTerminalProjectionPort for StewardshipService {
    async fn active_goal_for_terminal_projection(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<StewardshipGoal>> {
        self.active_goal_for_session(session_id).await
    }

    async fn record_terminal_projection_goal_link(
        &self,
        goal_id: StewardshipGoalId,
        kind: GoalMemoryLinkKind,
        source_id: String,
        source_description: String,
        dedupe_key: String,
        confidence: u8,
    ) -> Result<()> {
        self.record_goal_memory_link(
            goal_id,
            kind,
            source_id,
            source_description,
            dedupe_key,
            confidence,
        )
        .await?;
        Ok(())
    }
}
