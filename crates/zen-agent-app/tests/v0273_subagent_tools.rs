use std::time::Duration;

use anyhow::{Context, Result};
use uuid::Uuid;
use zen_agent_domain::SubagentState;
use zen_agent_ports::{ChildTerminal, ClaimChild, SubagentRunStorePort};

#[path = "../../zen-agent-adapters/tests/support/v0273_subagents.rs"]
mod support;

#[tokio::test]
async fn v0273_tool_result_isolation() -> Result<()> {
    let (_temp, store, mut db, create) = support::active_parent().await?;
    let foreign = support::seed_parent(&mut db, create.now).await?;
    support::approve_children(&store, &create, 1).await?;
    let lease = store
        .claim_child(ClaimChild {
            worker: Uuid::new_v4(),
            now: create.now,
            max_running: 2,
            lease_secs: 30,
        })
        .await?
        .context("approved child")?;
    let child = lease.child_id.clone();
    let cursor = store.list_subagents(&create.parent).await?.next_cursor;
    let finished = store
        .finish_child(
            &lease,
            ChildTerminal::Completed {
                summary: "Finding".into(),
                body: "第一条证据".into(),
                sources: vec![],
                gaps: vec![],
            },
            create.now,
        )
        .await?;
    assert_eq!(finished, SubagentState::Completed);
    assert!(store
        .read_subagent_result(&foreign.parent, &child, 0, 64)
        .await
        .is_err());
    assert!(store
        .wait_subagents(&foreign.parent, &[child.clone()], 0, Duration::ZERO)
        .await
        .is_err());
    let changes = store
        .wait_subagents(&create.parent, &[child.clone()], cursor, Duration::ZERO)
        .await?;
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].untrusted_summary.as_deref(), Some("Finding"));
    assert!(changes[0].result_ref.is_some());
    assert!(store
        .wait_subagents(
            &create.parent,
            &[child.clone()],
            changes[0].cursor,
            Duration::ZERO
        )
        .await?
        .is_empty());
    let first = store
        .read_subagent_result(&create.parent, &child, 0, 5)
        .await?;
    assert_eq!(first.body, "第");
    let remainder = store
        .read_subagent_result(
            &create.parent,
            &child,
            first.next_offset.context("next page")?,
            64,
        )
        .await?;
    assert_eq!(remainder.body, "一条证据");
    sqlx::query("UPDATE subagent_results SET body_json = '[]' WHERE child_task_id = ?")
        .bind(child.0.to_string())
        .execute(&mut db)
        .await?;
    assert!(store
        .read_subagent_result(&create.parent, &child, 0, 64)
        .await
        .is_err());
    Ok(())
}
