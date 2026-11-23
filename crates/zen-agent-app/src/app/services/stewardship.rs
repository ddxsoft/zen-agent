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

mod diagnostics;
mod schedules;
mod triggers_and_resume;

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
            .queries()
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

#[cfg(test)]
mod t3_stewardship_convergence_tests {
    use anyhow::Result;
    use uuid::Uuid;

    #[tokio::test]
    async fn stewardship_and_autonomy_reject_missing_targets_and_invalid_level_without_side_effects(
    ) -> Result<()> {
        let app = crate::RuntimeTestBuilder::sqlite().build_app().await?;

        assert!(app
            .stewardship()
            .get_stewardship_goal(&Uuid::new_v4().to_string())
            .await?
            .is_none());
        assert!(app
            .stewardship()
            .list_stewardship_goals(None, 10)
            .await?
            .is_empty());
        assert!(app
            .stewardship()
            .cancel_follow_up(&Uuid::new_v4().to_string(), "missing".to_owned())
            .await
            .is_err());
        assert!(app.stewardship().list_ready_follow_ups(10).await?.is_empty());

        let before = app
            .autonomy()
            .get_workspace_autonomy_level("ws-default")
            .await?;
        assert!(app
            .autonomy()
            .set_workspace_autonomy_level("ws-default", "INVALID_AUTONOMY_LEVEL")
            .await
            .is_err());
        let after = app
            .autonomy()
            .get_workspace_autonomy_level("ws-default")
            .await?;
        assert_eq!(before.level, after.level);
        Ok(())
    }

    #[test]
    fn stewardship_and_autonomy_eliminate_pass_throughs_and_split_submodules() {
        let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let scheduler_comp = std::fs::read_to_string(
            manifest_dir.join("src/app/composition/channel_stewardship_scheduler.rs"),
        )
        .expect("read channel_stewardship_scheduler.rs");
        for removed in [
            "async fn create_stewardship_goal(",
            "async fn list_stewardship_goals(",
            "async fn get_stewardship_goal(",
            "async fn list_goal_memory_links(",
            "async fn close_stewardship_goal(",
            "async fn create_follow_up(",
            "async fn list_follow_ups_for_goal(",
            "async fn get_follow_up(",
            "async fn cancel_follow_up(",
            "async fn explain_follow_up(",
            "async fn list_ready_follow_ups(",
            "async fn create_watch_trigger(",
            "async fn list_watch_triggers_for_goal(",
            "async fn get_watch_trigger(",
            "async fn list_schedule_intents(",
            "async fn create_schedule_intent(",
            "async fn get_schedule_intent(",
            "async fn preview_schedule(",
            "async fn list_upcoming_schedules(",
            "async fn cancel_schedule_intent(",
            "async fn approve_schedule_intent(",
            "async fn reject_schedule_intent(",
            "async fn activate_schedule_intent(",
            "async fn pause_recurring_trigger(",
            "async fn resume_recurring_trigger(",
            "async fn cancel_recurring_trigger(",
            "async fn list_scheduled_automation_runs_for_goal(",
            "async fn set_workspace_autonomy_level(",
            "async fn get_workspace_autonomy_level(",
            "async fn grant_delegation_scope(",
            "async fn revoke_delegation_scope(",
            "async fn list_delegation_scopes(",
            "async fn decide_autonomy(",
            "async fn list_autonomy_audit_events(",
        ] {
            assert!(
                !scheduler_comp.contains(removed),
                "stewardship/autonomy pure pass-through must be removed from composition layer: {removed}"
            );
        }

        let ext_comp = std::fs::read_to_string(
            manifest_dir.join("src/app/composition/extensions_memory_task_tool.rs"),
        )
        .expect("read extensions_memory_task_tool.rs");
        for removed in [
            "async fn active_goal_for_session(",
            "async fn record_goal_memory_link(",
        ] {
            assert!(
                !ext_comp.contains(removed),
                "stewardship goal link pure pass-through must be removed from composition layer: {removed}"
            );
        }

        let root = std::fs::read_to_string(manifest_dir.join("src/app/services/stewardship.rs"))
            .expect("read services/stewardship.rs");
        let prod = root.split("#[cfg(test)]").next().unwrap_or(&root);
        for submodule in [
            "mod diagnostics;",
            "mod schedules;",
            "mod triggers_and_resume;",
        ] {
            assert!(
                prod.contains(submodule),
                "services/stewardship.rs must declare split submodule {submodule}"
            );
        }
        for file in [
            "src/app/services/stewardship/diagnostics.rs",
            "src/app/services/stewardship/schedules.rs",
            "src/app/services/stewardship/triggers_and_resume.rs",
        ] {
            assert!(manifest_dir.join(file).is_file(), "missing {file}");
        }
    }
}
