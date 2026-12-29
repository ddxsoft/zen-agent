#[path = "support/fixture_database.rs"]
mod fixture_database;
use fixture_database::fixture_database_url;
mod mobile_common;
use anyhow::Result;
use mobile_common::Fixture;
use zen_agent_domain::{
    ExternalSourceId, ExternalSourceKind, SourceTransport, ToolPermissionLevel,
};
use zen_agent_ports::ExternalSourceTrustPolicyStorePort;
#[tokio::test]
async fn offline_mcp_approval_is_explicit_bound_readonly_and_profile_locked() -> Result<()> {
    let f = Fixture::new(true, false).await?;
    let mcp = f.dir.path().join(".zen-agent/mcp/fixture.toml");
    std::fs::write(
        &mcp,
        std::fs::read_to_string(&mcp)?
            .replace("server_id = \"fixture\"", "server_id = \"approved\""),
    )?;
    let bindings = f.layout.profile_dir.join("contracts/bindings.json");
    let mut rows: serde_json::Value = serde_json::from_slice(&std::fs::read(&bindings)?)?;
    rows[0]["server_id"] = serde_json::json!("approved");
    std::fs::write(bindings, serde_json::to_vec(&rows)?)?;
    let url = fixture_database_url(&f.layout.database_url()).await?;
    let store = zen_agent_adapters::SqliteRuntimeStateStore::connect(&url).await?;
    let source = ExternalSourceId::new("mcp.approved")?;
    assert!(store
        .get_trust_policy_for_source(ExternalSourceKind::Mcp, &source)
        .await?
        .is_none());
    // The offline migration needs exclusive access to SQLite's WAL and SHM files.
    drop(store);
    let approve = || {
        let mut c = tokio::process::Command::new(env!("CARGO_BIN_EXE_zen-agent-service"));
        c.args(["approve-readonly-http-mcp", "--profile-dir"])
            .arg(&f.layout.profile_dir)
            .args(["--server-id", "approved"]);
        c
    };
    let result = approve().output().await?;
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let url = fixture_database_url(&f.layout.database_url()).await?;
    let store = zen_agent_adapters::SqliteRuntimeStateStore::connect(&url).await?;
    let policy = store
        .get_trust_policy_for_source(ExternalSourceKind::Mcp, &source)
        .await?
        .expect("explicit saved approval");
    assert_eq!(
        policy.allowed_tool_permission_levels,
        vec![ToolPermissionLevel::Read]
    );
    assert_eq!(policy.allowed_transports, vec![SourceTransport::Http]);
    assert!(policy.allow_network_egress);
    assert!(!policy.allow_local_process);
    drop(store);
    let _owner = zen_agent_service::mobile::ProfileOwner::acquire(&f.layout.profile_dir)?;
    let result = approve().output().await?;
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("profile_in_use"));
    Ok(())
}
