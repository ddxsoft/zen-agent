use anyhow::Result;
use uuid::Uuid;
use zen_agent_domain::SubagentResourceLimit;
use zen_agent_ports::{ClaimChild, DispatchCommit, DispatchIntent, SubagentRunStorePort};

#[path = "../../zen-agent-adapters/tests/support/v0273_subagents.rs"]
#[allow(dead_code)]
mod support;

#[tokio::test]
async fn v0273_dispatch_budget_conserves_reservations() -> Result<()> {
    let (_temporary, store, mut db, create) = support::active_parent().await?;
    support::approve_children(&store, &create, 2).await?;
    let lease = store
        .claim_child(ClaimChild {
            worker: Uuid::new_v4(),
            now: create.now,
            max_running: 2,
            lease_secs: 30,
        })
        .await?
        .unwrap();
    let intent = DispatchIntent {
        lease,
        step: 1,
        now: create.now,
        resources: SubagentResourceLimit {
            model_steps: 1,
            input_tokens: 1000,
            output_tokens: 250,
        },
    };
    let (first, replay) = tokio::join!(
        store.commit_dispatch(intent.clone()),
        store.commit_dispatch(intent.clone())
    );
    let commits = [first?, replay?];
    assert!(commits.contains(&DispatchCommit::Granted));
    assert!(commits.contains(&DispatchCommit::AlreadyCommitted));
    let mut over = intent;
    over.step = 2;
    over.resources.output_tokens = 10_000;
    assert!(store.commit_dispatch(over).await.is_err());
    let spent: i64 = sqlx::query_scalar(
        "SELECT SUM(consumed) FROM subagent_budget_reservations WHERE dimension = 'model_steps'",
    )
    .fetch_one(&mut db)
    .await?;
    assert_eq!(spent, 1);
    let reserved: i64 = sqlx::query_scalar(
        "SELECT SUM(reserved) FROM subagent_budget_reservations WHERE dimension = 'model_steps'",
    )
    .fetch_one(&mut db)
    .await?;
    assert_eq!(reserved, 16);
    Ok(())
}
