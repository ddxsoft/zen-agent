use crate::args::{
    FollowUpCommand, MemoryCommand, ScheduleCommand, ScheduledAutomationCommand,
    StewardshipCommand, StewardshipGoalCommand, TriggerCommand,
};

use super::{CommandContext, CommandResult};

pub(crate) async fn dispatch_typed(
    context: &CommandContext,
    command: StewardshipCommand,
) -> CommandResult {
    let endpoint = context.client.endpoint().to_owned();
    let result = match command {
        StewardshipCommand::Goal { command } => match command {
            StewardshipGoalCommand::Create {
                title,
                success_criteria,
                scope,
            } => {
                crate::run_stewardship_goal_create_command(endpoint, title, success_criteria, scope)
                    .await
            }
            StewardshipGoalCommand::List { state, limit } => {
                crate::run_stewardship_goal_list_command(endpoint, state, limit).await
            }
            StewardshipGoalCommand::Inspect { goal_id } => {
                crate::run_stewardship_goal_inspect_command(endpoint, goal_id).await
            }
            StewardshipGoalCommand::Close { goal_id, reason } => {
                crate::run_stewardship_goal_close_command(endpoint, goal_id, reason).await
            }
        },
        StewardshipCommand::FollowUp { command } => match command {
            FollowUpCommand::Create {
                goal_id,
                session_id,
                action_summary,
            } => {
                crate::run_follow_up_create_command(endpoint, goal_id, session_id, action_summary)
                    .await
            }
            FollowUpCommand::List { goal_id, limit } => {
                crate::run_follow_up_list_command(endpoint, goal_id, limit).await
            }
            FollowUpCommand::Inspect { follow_up_id } => {
                crate::run_follow_up_inspect_command(endpoint, follow_up_id).await
            }
            FollowUpCommand::Cancel {
                follow_up_id,
                reason,
            } => crate::run_follow_up_cancel_command(endpoint, follow_up_id, reason).await,
            FollowUpCommand::Explain { follow_up_id } => {
                crate::run_follow_up_explain_command(endpoint, follow_up_id).await
            }
            FollowUpCommand::DraftResume {
                follow_up_id,
                reason,
            } => crate::run_follow_up_draft_resume_command(endpoint, follow_up_id, reason).await,
        },
        StewardshipCommand::Trigger { command } => match command {
            TriggerCommand::CreateTime {
                goal_id,
                follow_up_id,
                due_at_rfc3339,
            } => {
                crate::run_trigger_create_time_command(
                    endpoint,
                    goal_id,
                    follow_up_id,
                    due_at_rfc3339,
                )
                .await
            }
            TriggerCommand::List { goal_id, limit } => {
                crate::run_trigger_list_command(endpoint, goal_id, limit).await
            }
            TriggerCommand::Tick { limit } => {
                crate::run_trigger_tick_command(endpoint, limit).await
            }
            TriggerCommand::Resume {
                follow_up_id,
                reason,
            } => crate::run_trigger_resume_command(endpoint, follow_up_id, reason).await,
        },
        StewardshipCommand::Schedule { command } => match command {
            ScheduleCommand::Preview {
                schedule_intent_id,
                now,
            } => crate::run_schedule_preview_command(endpoint, schedule_intent_id, now).await,
            ScheduleCommand::Inspect { schedule_intent_id } => {
                crate::run_schedule_intent_inspect_command(endpoint, schedule_intent_id).await
            }
            ScheduleCommand::List {
                workspace,
                state,
                limit,
            } => crate::run_schedule_intent_list_command(endpoint, workspace, state, limit).await,
            ScheduleCommand::Upcoming {
                workspace,
                now,
                limit,
            } => crate::run_schedule_upcoming_command(endpoint, workspace, now, limit).await,
            ScheduleCommand::Approve {
                schedule_intent_id,
                reason,
            } => crate::run_schedule_approve_command(endpoint, schedule_intent_id, reason).await,
            ScheduleCommand::Reject {
                schedule_intent_id,
                reason,
            } => crate::run_schedule_reject_command(endpoint, schedule_intent_id, reason).await,
            ScheduleCommand::Activate {
                schedule_intent_id,
                reason,
            } => crate::run_schedule_activate_command(endpoint, schedule_intent_id, reason).await,
            ScheduleCommand::Pause {
                watch_trigger_id,
                reason,
            } => crate::run_schedule_pause_command(endpoint, watch_trigger_id, reason).await,
            ScheduleCommand::Resume {
                watch_trigger_id,
                reason,
            } => crate::run_schedule_resume_command(endpoint, watch_trigger_id, reason).await,
            ScheduleCommand::Cancel {
                watch_trigger_id,
                reason,
            } => crate::run_schedule_cancel_command(endpoint, watch_trigger_id, reason).await,
        },
        StewardshipCommand::ScheduledAutomation { command } => match command {
            ScheduledAutomationCommand::Tick {
                workspace_id,
                limit,
            } => crate::run_scheduled_automation_tick_command(endpoint, workspace_id, limit).await,
            ScheduledAutomationCommand::List { goal_id, limit } => {
                crate::run_scheduled_automation_list_command(endpoint, goal_id, limit).await
            }
        },
        StewardshipCommand::Memory { command } => match command {
            MemoryCommand::List { goal_id, limit } => {
                crate::run_goal_memory_list_command(endpoint, goal_id, limit).await
            }
        },
    };
    super::rendered_outcome(result)
}
