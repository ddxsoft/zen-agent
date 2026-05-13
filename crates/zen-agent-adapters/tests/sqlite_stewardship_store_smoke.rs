use anyhow::Result;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    FollowUpTask, FollowUpTaskId, GoalMemoryLink, GoalMemoryLinkKind, SessionId, StewardshipGoal,
    StewardshipGoalId, TaskId, WatchTrigger,
};
use zen_agent_ports::StewardshipStorePort;

#[tokio::test]
async fn sqlite_stewardship_store_persists_goal_followup_trigger_and_memory_link() -> Result<()> {
    let db_url = temp_sqlite_database_url("stewardship-store");
    let now = OffsetDateTime::now_utc();
    let first = SqliteRuntimeStateStore::connect(&db_url).await?;

    let goal = first
        .upsert_goal(StewardshipGoal::new(
            StewardshipGoalId(Uuid::new_v4()),
            "default",
            "Track customer reply",
            "Draft response after reply arrives.",
            "Draft only; ask before sending.",
            now,
        ))
        .await?;
    let follow_up = first
        .upsert_follow_up(FollowUpTask::new(
            FollowUpTaskId(Uuid::new_v4()),
            goal.goal_id.clone(),
            SessionId(Uuid::new_v4()),
            "Prepare draft after customer replies",
            now,
        ))
        .await?;
    let trigger = first
        .upsert_watch_trigger(WatchTrigger::time_due(
            Uuid::new_v4(),
            goal.goal_id.clone(),
            follow_up.follow_up_task_id.clone(),
            now + Duration::minutes(15),
            now,
        ))
        .await?;
    first
        .record_goal_memory_link(GoalMemoryLink::new(
            Uuid::new_v4(),
            goal.goal_id.clone(),
            GoalMemoryLinkKind::Task,
            TaskId(Uuid::new_v4()),
            "source task",
            now,
        ))
        .await?;
    drop(first);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    assert!(reopened.get_goal(&goal.goal_id).await?.is_some());
    assert!(reopened
        .get_follow_up(&follow_up.follow_up_task_id)
        .await?
        .is_some());
    assert!(reopened
        .get_watch_trigger(&trigger.watch_trigger_id)
        .await?
        .is_some());
    assert_eq!(
        reopened
            .list_goal_memory_links(&goal.goal_id, 10)
            .await?
            .len(),
        1
    );
    assert_eq!(
        reopened
            .list_active_watch_triggers_due_before(now + Duration::hours(1), 10)
            .await?
            .len(),
        1
    );
    Ok(())
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", uuid::Uuid::new_v4()));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}
