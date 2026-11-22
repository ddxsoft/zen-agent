mod mobile_common;
use anyhow::{Context, Result};
use mobile_common::*;
use serde_json::json;
use std::sync::atomic::Ordering;
#[tokio::test]
async fn restart_never_redispatches_accepted_turn() -> Result<()> {
    let f = Fixture::new(true, true).await?;
    let mut child = f.child()?;
    f.ready(&mut child).await?;
    let (id, turn) = f.accepted().await?;
    tokio::time::timeout(std::time::Duration::from_secs(5), f.model.entered.acquire())
        .await??
        .forget();
    tokio::time::timeout(std::time::Duration::from_secs(6), child.kill()).await??;
    assert!(!child.wait().await?.success());
    let mut next = f.child()?;
    f.ready(&mut next).await?;
    let (status, record) = f
        .request(
            "GET",
            &format!("/api/v1/sessions/{id}/turns/{turn}"),
            json!(null),
        )
        .await?;
    assert_eq!(status, 200);
    assert_eq!(record["status"], "interrupted");
    assert_eq!(record["execution_blocked"], true);
    assert_eq!(f.model.calls.load(Ordering::SeqCst), 1);
    assert_eq!(f.request("POST",&format!("/api/v1/sessions/{id}/messages"),json!({"client_message_id":uuid::Uuid::new_v4(),"text":"must stay blocked","context_refs":[]})).await?.0,409);
    Fixture::stop(&mut next).await?;
    f.model.release.add_permits(1);
    Ok(())
}
#[tokio::test]
async fn uncertain_execution_blocks_session_until_confirmed() -> Result<()> {
    let f = Fixture::new(true, true).await?;
    let mut child = f.child()?;
    f.ready(&mut child).await?;
    let (id, turn) = f.accepted().await?;
    tokio::time::timeout(std::time::Duration::from_secs(5), f.model.entered.acquire())
        .await??
        .forget();
    tokio::time::timeout(std::time::Duration::from_secs(6), child.kill()).await??;
    child.wait().await?;
    let mut next = f.child()?;
    f.ready(&mut next).await?;
    let rejected = tokio::process::Command::new(env!("CARGO_BIN_EXE_zen-agent-service"))
        .args(["confirm-remote-stop", "--profile-dir"])
        .arg(&f.layout.profile_dir)
        .args([
            "--turn-id",
            &turn,
            "--reason",
            "fixture model still owned by active profile",
        ])
        .output()
        .await?;
    assert!(!rejected.status.success());
    Fixture::stop(&mut next).await?;
    f.model.release.add_permits(1);
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        while f.model.finished.load(Ordering::SeqCst) == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .context("fixture backend operation did not end")?;
    let confirmed = tokio::process::Command::new(env!("CARGO_BIN_EXE_zen-agent-service"))
        .args(["confirm-remote-stop", "--profile-dir"])
        .arg(&f.layout.profile_dir)
        .args([
            "--turn-id",
            &turn,
            "--reason",
            "fixture external operation has actually ended",
        ])
        .output()
        .await?;
    assert!(
        confirmed.status.success(),
        "{}",
        String::from_utf8_lossy(&confirmed.stderr)
    );
    let record = f.admission(&id, &turn).await?;
    assert_eq!(
        record.status,
        zen_agent_domain::mobile_access::PublicTurnStatus::Interrupted
    );
    assert!(!record.execution_blocked);
    Ok(())
}
