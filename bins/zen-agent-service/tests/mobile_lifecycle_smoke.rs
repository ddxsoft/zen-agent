#![cfg(unix)]
mod mobile_common;
use anyhow::Result;
use mobile_common::*;
use serde_json::json;
#[tokio::test]
async fn second_profile_owner_fails_before_migration() -> Result<()> {
    let f = Fixture::new(true, false).await?;
    let _owner = zen_agent_service::mobile::ProfileOwner::acquire(&f.layout.profile_dir)?;
    let sentinel = b"fixture: migration must never open this";
    std::fs::write(&f.layout.state_db_path, sentinel)?;
    let mut second = f.child()?;
    let status = tokio::time::timeout(std::time::Duration::from_secs(5), second.wait()).await??;
    assert!(!status.success());
    assert_eq!(std::fs::read(&f.layout.state_db_path)?, sentinel);
    assert!(
        std::fs::read_to_string(f.layout.profile_dir.join("child.log"))?.contains("profile_in_use")
    );
    Ok(())
}
#[tokio::test]
async fn signal_stops_listeners_drains_and_persists_within_grace() -> Result<()> {
    let f = Fixture::new(true, true).await?;
    let mut child = f.child()?;
    f.ready(&mut child).await?;
    let (id, turn) = f.accepted().await?;
    tokio::time::timeout(std::time::Duration::from_secs(5), f.model.entered.acquire())
        .await??
        .forget();
    let response = reqwest::Client::new()
        .get(format!("http://{}/api/v1/sessions/{id}/events", f.http))
        .header("host", "mobile.fixture")
        .bearer_auth(&f.token)
        .send()
        .await?;
    Fixture::stop(&mut child).await?;
    drop(response);
    assert!(tokio::net::TcpStream::connect(f.http).await.is_err());
    assert!(tokio::net::TcpStream::connect(f.grpc).await.is_err());
    let record = f.admission(&id, &turn).await?;
    assert_ne!(
        record.status,
        zen_agent_domain::mobile_access::PublicTurnStatus::Succeeded
    );
    if record.status != zen_agent_domain::mobile_access::PublicTurnStatus::Cancelled {
        assert_eq!(
            record.status,
            zen_agent_domain::mobile_access::PublicTurnStatus::Interrupted
        );
        assert!(record.execution_blocked);
    }
    f.model.release.add_permits(1);
    Ok(())
}
#[tokio::test]
async fn idle_sigint_exits_successfully_and_releases_profile() -> Result<()> {
    let f = Fixture::new(true, false).await?;
    let mut child = f.child()?;
    f.ready(&mut child).await?;
    Fixture::signal(&child, "INT").await?;
    assert!(
        tokio::time::timeout(std::time::Duration::from_secs(6), child.wait())
            .await??
            .success()
    );
    let mut next = f.child()?;
    f.ready(&mut next).await?;
    assert_eq!(
        f.request("GET", "/api/v1/artifacts", json!(null)).await?.0,
        200
    );
    Fixture::stop(&mut next).await?;
    Ok(())
}

#[tokio::test]
async fn startup_dependency_and_migration_failures_exit_nonzero() -> Result<()> {
    for migration in [false, true] {
        let f = Fixture::new(true, false).await?;
        if migration {
            std::fs::write(
                f.layout.profile_dir.join("access.sqlite3"),
                b"invalid sqlite fixture",
            )?;
        } else {
            std::fs::write(f.layout.profile_dir.join("identity.json"), b"{}")?;
        }
        let mut child = f.child()?;
        let status =
            tokio::time::timeout(std::time::Duration::from_secs(6), child.wait()).await??;
        assert!(!status.success());
        assert!(tokio::net::TcpStream::connect(f.http).await.is_err());
    }
    Ok(())
}
