mod mobile_common;
use anyhow::Result;
use mobile_common::*;
use serde_json::json;
use std::sync::Arc;
#[tokio::test]
async fn http_and_grpc_share_one_runtime_and_mcp_client() -> Result<()> {
    let f = Fixture::new(true, false).await?;
    let composition = zen_agent_service::mobile::ServiceComposition::new(f.config()?).await?;
    let grpc = composition.grpc().shared_app();
    let http = composition.mobile().unwrap().runtime();
    assert_eq!(
        grpc.runtime_architecture_snapshot_for_test()
            .dependency_identity,
        http.runtime_architecture_snapshot_for_test()
            .dependency_identity
    );
    assert_eq!(
        grpc.runtime_architecture_snapshot_for_test()
            .topology_identity,
        http.runtime_architecture_snapshot_for_test()
            .topology_identity
    );
    assert!(Arc::ptr_eq(
        &grpc.tool_execution_gate().unwrap(),
        &http.tool_execution_gate().unwrap()
    ));
    let session = composition
        .mobile()
        .unwrap()
        .remote_sessions()
        .create_session(
            &f.principal(),
            &zen_agent_domain::mobile_access::CreateSessionCommand { title: None },
        )
        .await?;
    assert!(grpc
        .session()
        .get_session(session.session_id)
        .await?
        .is_some());
    composition.shutdown().await?;
    Ok(())
}
#[tokio::test]
async fn disabled_http_preserves_existing_service() -> Result<()> {
    let f = Fixture::new(false, false).await?;
    assert!(f.config()?.mobile_http.is_none());
    let mut child = f.child()?;
    let endpoint = format!("http://{}", f.grpc);
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            if let Ok(mut client) =
                zen_agent_proto::control::health_control_client::HealthControlClient::connect(
                    endpoint.clone(),
                )
                .await
            {
                if client
                    .check(zen_agent_proto::control::HealthCheckRequest {})
                    .await
                    .is_ok()
                {
                    break;
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await?;
    assert!(!f.layout.profile_dir.join("access.sqlite3").exists());
    assert!(tokio::net::TcpStream::connect(f.http).await.is_err());
    Fixture::stop(&mut child).await?;
    Ok(())
}
#[tokio::test]
async fn real_http_discovery_and_grpc_observe_the_same_session() -> Result<()> {
    let f = Fixture::new(true, false).await?;
    let mut child = f.child()?;
    f.ready(&mut child).await?;
    let (status, me) = f.request("GET", "/api/v1/me", json!(null)).await?;
    assert_eq!(status, 200);
    assert_eq!(me["subject"], "member-a");
    let (_, s) = f.request("POST", "/api/v1/sessions", json!({})).await?;
    let mut grpc = zen_agent_proto::control::session_control_client::SessionControlClient::connect(
        format!("http://{}", f.grpc),
    )
    .await?;
    let session = grpc
        .get_session(zen_agent_proto::control::GetSessionRequest {
            session_id: s["session_id"].as_str().unwrap().into(),
        })
        .await?
        .into_inner();
    assert_eq!(session.session_id, s["session_id"]);
    let health = reqwest::get(format!("http://{}/health/ready", f.http))
        .await?
        .json::<serde_json::Value>()
        .await?;
    assert_eq!(health, json!({"ready":true}));
    Fixture::stop(&mut child).await?;
    Ok(())
}

#[tokio::test]
async fn real_mobile_http_serves_the_skill_catalog() -> Result<()> {
    let f = Fixture::new(true, false).await?;
    let mut child = f.child()?;
    f.ready(&mut child).await?;
    let (status, catalog) = f
        .request("GET", "/api/v1/skills/catalog", json!(null))
        .await?;
    assert_eq!(status, 200, "{catalog}");
    assert!(catalog["entries"].is_array());
    Fixture::stop(&mut child).await?;
    Ok(())
}

#[tokio::test]
async fn running_mcp_outage_does_not_block_owned_history_reads() -> Result<()> {
    let f = Fixture::new(true, false).await?;
    let mut child = f.child()?;
    f.ready(&mut child).await?;
    let (_, session) = f.request("POST", "/api/v1/sessions", json!({})).await?;
    f.stop_mcp();
    let id = session["session_id"].as_str().unwrap();
    assert_eq!(
        f.request(
            "GET",
            &format!("/api/v1/sessions/{id}/messages"),
            json!(null)
        )
        .await?
        .0,
        200
    );
    assert_eq!(
        f.request("GET", "/api/v1/artifacts", json!(null)).await?.0,
        200
    );
    Fixture::stop(&mut child).await?;
    Ok(())
}
