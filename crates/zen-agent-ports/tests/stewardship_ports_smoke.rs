use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    FollowUpTask, FollowUpTaskId, GoalMemoryLink, ScheduleIntent, ScheduleIntentId,
    ScheduledAutomationExecutionRecord, ScheduledAutomationRun, ScheduledAutomationRunId,
    SchedulerClaim, SchedulerMutationOutcome, StewardshipGoal, StewardshipGoalId, TaskId,
    WatchTrigger, WatchTriggerId,
};
use zen_agent_ports::{
    ClaimedScheduledAutomationRun, RecurringTriggerOccurrenceReservationOutcome,
    RecurringTriggerOccurrenceReservationRequest, ScheduledAutomationClaimRequest,
    ScheduledAutomationCompletionRequest, ScheduledAutomationFailureRequest,
    ScheduledAutomationLeaseRenewRequest, ScheduledAutomationRecoveryRequest,
    ScheduledAutomationRecoverySummary, StewardshipStorePort,
};

#[tokio::test]
async fn stewardship_store_port_covers_goals_followups_triggers_and_memory_links() -> Result<()> {
    struct PlaceholderStore;

    #[async_trait]
    impl StewardshipStorePort for PlaceholderStore {
        async fn upsert_goal(&self, goal: StewardshipGoal) -> Result<StewardshipGoal> {
            Ok(goal)
        }

        async fn get_goal(&self, _goal_id: &StewardshipGoalId) -> Result<Option<StewardshipGoal>> {
            Ok(None)
        }

        async fn list_goals(
            &self,
            _state: Option<&str>,
            _limit: usize,
        ) -> Result<Vec<StewardshipGoal>> {
            Ok(vec![])
        }

        async fn upsert_follow_up(&self, follow_up: FollowUpTask) -> Result<FollowUpTask> {
            Ok(follow_up)
        }

        async fn get_follow_up(
            &self,
            _follow_up_task_id: &FollowUpTaskId,
        ) -> Result<Option<FollowUpTask>> {
            Ok(None)
        }

        async fn list_follow_ups_for_goal(
            &self,
            _goal_id: &StewardshipGoalId,
            _limit: usize,
        ) -> Result<Vec<FollowUpTask>> {
            Ok(vec![])
        }

        async fn list_ready_follow_ups(&self, _limit: usize) -> Result<Vec<FollowUpTask>> {
            Ok(vec![])
        }

        async fn upsert_watch_trigger(&self, trigger: WatchTrigger) -> Result<WatchTrigger> {
            Ok(trigger)
        }

        async fn get_watch_trigger(
            &self,
            _watch_trigger_id: &WatchTriggerId,
        ) -> Result<Option<WatchTrigger>> {
            Ok(None)
        }

        async fn list_active_watch_triggers_due_before(
            &self,
            _now: OffsetDateTime,
            _limit: usize,
        ) -> Result<Vec<WatchTrigger>> {
            Ok(vec![])
        }

        async fn list_active_channel_message_watch_triggers(
            &self,
            _channel_adapter_id: &str,
            _external_thread_id: &str,
            _limit: usize,
        ) -> Result<Vec<WatchTrigger>> {
            Ok(vec![])
        }

        async fn list_active_task_outcome_watch_triggers(
            &self,
            _task_id: &TaskId,
            _limit: usize,
        ) -> Result<Vec<WatchTrigger>> {
            Ok(vec![])
        }

        async fn list_watch_triggers_for_goal(
            &self,
            _goal_id: &StewardshipGoalId,
            _limit: usize,
        ) -> Result<Vec<WatchTrigger>> {
            Ok(vec![])
        }

        async fn upsert_schedule_intent(&self, intent: ScheduleIntent) -> Result<ScheduleIntent> {
            Ok(intent)
        }

        async fn get_schedule_intent(
            &self,
            _intent_id: &ScheduleIntentId,
        ) -> Result<Option<ScheduleIntent>> {
            Ok(None)
        }

        async fn list_schedule_intents(
            &self,
            _workspace_id: &str,
            _state: Option<&str>,
            _limit: usize,
        ) -> Result<Vec<ScheduleIntent>> {
            Ok(vec![])
        }

        async fn list_schedule_intents_for_goal(
            &self,
            _goal_id: &StewardshipGoalId,
            _limit: usize,
        ) -> Result<Vec<ScheduleIntent>> {
            Ok(vec![])
        }

        async fn reserve_recurring_trigger_occurrence(
            &self,
            _request: RecurringTriggerOccurrenceReservationRequest,
        ) -> Result<RecurringTriggerOccurrenceReservationOutcome> {
            Ok(RecurringTriggerOccurrenceReservationOutcome::StaleTrigger)
        }

        async fn claim_scheduled_automation_runs(
            &self,
            _request: ScheduledAutomationClaimRequest,
        ) -> Result<Vec<ClaimedScheduledAutomationRun>> {
            Ok(vec![])
        }

        async fn get_scheduled_automation_execution(
            &self,
            _run_id: &ScheduledAutomationRunId,
        ) -> Result<Option<ScheduledAutomationExecutionRecord>> {
            Ok(None)
        }

        async fn begin_scheduled_automation_action(
            &self,
            _claim: SchedulerClaim,
            _now: OffsetDateTime,
        ) -> Result<SchedulerMutationOutcome> {
            Ok(SchedulerMutationOutcome::InvalidState)
        }

        async fn renew_scheduled_automation_lease(
            &self,
            _request: ScheduledAutomationLeaseRenewRequest,
        ) -> Result<SchedulerMutationOutcome> {
            Ok(SchedulerMutationOutcome::InvalidState)
        }

        async fn complete_scheduled_automation_run(
            &self,
            _request: ScheduledAutomationCompletionRequest,
        ) -> Result<SchedulerMutationOutcome> {
            Ok(SchedulerMutationOutcome::InvalidState)
        }

        async fn fail_scheduled_automation_run(
            &self,
            _request: ScheduledAutomationFailureRequest,
        ) -> Result<SchedulerMutationOutcome> {
            Ok(SchedulerMutationOutcome::InvalidState)
        }

        async fn recover_expired_scheduled_automation_runs(
            &self,
            _request: ScheduledAutomationRecoveryRequest,
        ) -> Result<ScheduledAutomationRecoverySummary> {
            Ok(ScheduledAutomationRecoverySummary::default())
        }
        async fn upsert_scheduled_automation_run(
            &self,
            run: ScheduledAutomationRun,
        ) -> Result<ScheduledAutomationRun> {
            Ok(run)
        }

        async fn get_scheduled_automation_run_by_dedupe_key(
            &self,
            _dedupe_key: &str,
        ) -> Result<Option<ScheduledAutomationRun>> {
            Ok(None)
        }

        async fn list_scheduled_automation_runs_for_goal(
            &self,
            _goal_id: &StewardshipGoalId,
            _limit: usize,
        ) -> Result<Vec<ScheduledAutomationRun>> {
            Ok(vec![])
        }

        async fn list_scheduled_automation_candidates(
            &self,
            _workspace_id: &str,
            _limit: usize,
        ) -> Result<Vec<WatchTrigger>> {
            Ok(vec![])
        }

        async fn record_goal_memory_link(&self, link: GoalMemoryLink) -> Result<GoalMemoryLink> {
            Ok(link)
        }

        async fn list_goal_memory_links(
            &self,
            _goal_id: &StewardshipGoalId,
            _limit: usize,
        ) -> Result<Vec<GoalMemoryLink>> {
            Ok(vec![])
        }
    }

    fn assert_port<T: StewardshipStorePort>() {}
    assert_port::<PlaceholderStore>();

    let now = OffsetDateTime::now_utc();
    let goal = StewardshipGoal::new(
        StewardshipGoalId(Uuid::new_v4()),
        "default",
        "Track reply",
        "Wait for reply.",
        "Draft only.",
        now,
    );
    assert_eq!(goal.workspace_id, "default");
    Ok(())
}
#[test]
fn scheduled_automation_scheduler_contract_is_exported() {
    #[allow(clippy::too_many_arguments)] // Compile-time contract covers all related port types together.
    fn assert_contract(
        _reservation: Option<RecurringTriggerOccurrenceReservationRequest>,
        _reservation_outcome: Option<RecurringTriggerOccurrenceReservationOutcome>,
        _claim: Option<ScheduledAutomationClaimRequest>,
        _claimed: Option<ClaimedScheduledAutomationRun>,
        _renew: Option<ScheduledAutomationLeaseRenewRequest>,
        _completion: Option<ScheduledAutomationCompletionRequest>,
        _failure: Option<ScheduledAutomationFailureRequest>,
        _recovery: Option<ScheduledAutomationRecoveryRequest>,
        _summary: Option<ScheduledAutomationRecoverySummary>,
    ) {
    }
    assert_contract(None, None, None, None, None, None, None, None, None);
}
