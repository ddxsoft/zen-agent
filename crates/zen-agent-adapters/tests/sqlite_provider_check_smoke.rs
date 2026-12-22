use std::path::PathBuf;

use anyhow::Result;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{ProviderCheckEvidence, ProviderCheckEvidenceInput};
use zen_agent_ports::ProviderCheckStorePort;

#[tokio::test]
async fn sqlite_provider_check_store_persists_latest_redacted_evidence_by_profile() -> Result<()> {
    let db_url = temp_sqlite_database_url("provider-check");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;

    store
        .record_provider_check_evidence(evidence(
            "anthropic-runtime",
            "2026-05-28T00:00:00Z",
            "failed",
        )?)
        .await?;
    store
        .record_provider_check_evidence(evidence(
            "anthropic-runtime",
            "2026-05-28T00:01:00Z",
            "ready",
        )?)
        .await?;
    store
        .record_provider_check_evidence(evidence(
            "anthropic-backup",
            "2026-05-28T00:02:00Z",
            "blocked",
        )?)
        .await?;

    let latest = store
        .latest_provider_check_evidence("anthropic-runtime")
        .await?
        .expect("latest provider check evidence");
    assert_eq!(latest.status, "ready");
    assert_eq!(latest.reason_code, "provider.anthropic.check.ready");
    assert_eq!(latest.checked_at, "2026-05-28T00:01:00Z");
    assert_eq!(latest.redaction_marker, "secret_redacted");

    let backup = store
        .latest_provider_check_evidence("anthropic-backup")
        .await?
        .expect("isolated backup evidence");
    assert_eq!(backup.status, "blocked");
    assert_eq!(backup.profile_name, "anthropic-backup");

    let batch = store
        .latest_provider_check_evidence_batch(&[
            "anthropic-runtime".to_owned(),
            "anthropic-backup".to_owned(),
            "missing-profile".to_owned(),
        ])
        .await?;
    assert_eq!(batch.len(), 2);
    assert_eq!(batch["anthropic-runtime"].status, "ready");
    assert_eq!(batch["anthropic-runtime"].checked_at, "2026-05-28T00:01:00Z");
    assert_eq!(batch["anthropic-backup"].status, "blocked");
    assert!(!batch.contains_key("missing-profile"));
    assert!(store.latest_provider_check_evidence_batch(&[]).await?.is_empty());

    let serialized = serde_json::to_string(&latest)?;
    assert!(serialized.contains("ZEN_AGENT_TEST_ANTHROPIC_API_KEY"));
    assert!(!serialized.contains("sk-ant"));
    Ok(())
}

fn evidence(profile_name: &str, checked_at: &str, status: &str) -> Result<ProviderCheckEvidence> {
    ProviderCheckEvidence::new(ProviderCheckEvidenceInput {
        provider: "anthropic".to_owned(),
        provider_family: "anthropic".to_owned(),
        profile_name: profile_name.to_owned(),
        profile_id: format!("{profile_name}-id"),
        active_model: "claude-sonnet-4-5".to_owned(),
        api_format: "anthropic_compatible".to_owned(),
        api_version: Some("2023-06-01".to_owned()),
        base_url_host_summary: Some("api.anthropic.com".to_owned()),
        transport: "http".to_owned(),
        credential_ref: Some("ZEN_AGENT_TEST_ANTHROPIC_API_KEY".to_owned()),
        trust_state: "trusted".to_owned(),
        endpoint_posture: "default_host".to_owned(),
        checked_at: checked_at.to_owned(),
        status: status.to_owned(),
        reason_code: format!("provider.anthropic.check.{status}"),
        message: format!("Provider check {status}"),
    })
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", Uuid::new_v4()));
    sqlite_url_from_path(path)
}

fn sqlite_url_from_path(path: PathBuf) -> String {
    let normalized = path.to_string_lossy().replace('\\', "/");
    format!("sqlite://{normalized}")
}
