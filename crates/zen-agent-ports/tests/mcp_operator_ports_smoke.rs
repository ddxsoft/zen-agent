use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    McpCatalogSanitizedResourceDescriptor, McpCatalogSanitizedToolDescriptor, McpCatalogSnapshot,
    McpCatalogSnapshotQuery, McpServerCheckEvidence, McpServerEnabledOverride, McpSseReasonCode,
    WorkspaceId,
};
use zen_agent_ports::McpOperatorStorePort;

type CatalogSnapshotKey = (String, String, String, String);

#[derive(Debug, Default, Clone)]
struct FakeMcpOperatorStore {
    overrides: Arc<Mutex<BTreeMap<(String, String), McpServerEnabledOverride>>>,
    evidence: Arc<Mutex<Vec<McpServerCheckEvidence>>>,
    catalog_snapshots: Arc<Mutex<BTreeMap<CatalogSnapshotKey, McpCatalogSnapshot>>>,
}

#[async_trait]
impl McpOperatorStorePort for FakeMcpOperatorStore {
    async fn get_mcp_server_enabled_override(
        &self,
        workspace_id: &WorkspaceId,
        server_id: &str,
    ) -> Result<Option<McpServerEnabledOverride>> {
        Ok(self
            .overrides
            .lock()
            .expect("override mutex")
            .get(&(workspace_id.0.clone(), server_id.to_owned()))
            .cloned())
    }

    async fn set_mcp_server_enabled_override(
        &self,
        override_record: McpServerEnabledOverride,
    ) -> Result<()> {
        self.overrides.lock().expect("override mutex").insert(
            (
                override_record.workspace_id.clone(),
                override_record.server_id.clone(),
            ),
            override_record,
        );
        Ok(())
    }

    async fn record_mcp_server_check_evidence(
        &self,
        evidence: McpServerCheckEvidence,
    ) -> Result<()> {
        self.evidence.lock().expect("evidence mutex").push(evidence);
        Ok(())
    }

    async fn latest_mcp_server_check_evidence(
        &self,
        workspace_id: &WorkspaceId,
        server_id: &str,
    ) -> Result<Option<McpServerCheckEvidence>> {
        Ok(self
            .evidence
            .lock()
            .expect("evidence mutex")
            .iter()
            .rev()
            .find(|evidence| {
                evidence.workspace_id == workspace_id.0 && evidence.server_id == server_id
            })
            .cloned())
    }

    async fn replace_catalog_snapshot(&self, snapshot: McpCatalogSnapshot) -> Result<()> {
        self.catalog_snapshots
            .lock()
            .expect("snapshot mutex")
            .insert(
                (
                    snapshot.workspace_id.clone(),
                    snapshot.server_id.clone(),
                    snapshot.config_digest.clone(),
                    snapshot.policy_revision.clone(),
                ),
                snapshot,
            );
        Ok(())
    }

    async fn current_catalog_snapshot(
        &self,
        query: McpCatalogSnapshotQuery,
    ) -> Result<Option<McpCatalogSnapshot>> {
        Ok(self
            .catalog_snapshots
            .lock()
            .expect("snapshot mutex")
            .get(&(
                query.workspace_id,
                query.server_id,
                query.config_digest,
                query.policy_revision,
            ))
            .cloned())
    }
}

#[tokio::test]
async fn mcp_operator_store_round_trips_enabled_override() -> Result<()> {
    let store = FakeMcpOperatorStore::default();
    let workspace_id = WorkspaceId("bootstrap".to_owned());

    assert!(store
        .get_mcp_server_enabled_override(&workspace_id, "docs")
        .await?
        .is_none());

    store
        .set_mcp_server_enabled_override(McpServerEnabledOverride {
            workspace_id: workspace_id.0.clone(),
            server_id: "docs".to_owned(),
            enabled: false,
            disabled_reason: Some("operator disabled".to_owned()),
            updated_at: "2026-05-25T00:00:00Z".to_owned(),
        })
        .await?;

    let record = store
        .get_mcp_server_enabled_override(&workspace_id, "docs")
        .await?
        .expect("override");
    assert!(!record.enabled);
    assert_eq!(record.disabled_reason.as_deref(), Some("operator disabled"));
    Ok(())
}

#[tokio::test]
async fn mcp_operator_store_returns_latest_check_evidence() -> Result<()> {
    let store = FakeMcpOperatorStore::default();
    let workspace_id = WorkspaceId("bootstrap".to_owned());

    assert!(store
        .latest_mcp_server_check_evidence(&workspace_id, "missing")
        .await?
        .is_none());

    store
        .record_mcp_server_check_evidence(evidence("one"))
        .await?;
    store
        .record_mcp_server_check_evidence(evidence("two"))
        .await?;

    let latest = store
        .latest_mcp_server_check_evidence(&workspace_id, "docs")
        .await?
        .expect("latest evidence");
    assert_eq!(latest.evidence_id, "two");
    Ok(())
}

#[tokio::test]
async fn catalog_snapshot_returns_current_record_for_exact_key() -> Result<()> {
    let store = FakeMcpOperatorStore::default();

    assert!(store
        .current_catalog_snapshot(catalog_query("sha256:config-a", "sha256:policy-a"))
        .await?
        .is_none());

    let snapshot = sample_catalog_snapshot("sha256:config-a", "sha256:policy-a");
    store.replace_catalog_snapshot(snapshot.clone()).await?;

    let current = store
        .current_catalog_snapshot(catalog_query("sha256:config-a", "sha256:policy-a"))
        .await?
        .expect("current snapshot");
    assert_eq!(current, snapshot);
    assert_eq!(current.tools.len(), 1);
    assert_eq!(current.tools[0].name, "search_docs");
    assert!(current.tools[0].read_only);
    Ok(())
}

#[tokio::test]
async fn catalog_snapshot_returns_none_for_different_config_digest() -> Result<()> {
    let store = FakeMcpOperatorStore::default();
    store
        .replace_catalog_snapshot(sample_catalog_snapshot(
            "sha256:config-a",
            "sha256:policy-a",
        ))
        .await?;

    assert!(store
        .current_catalog_snapshot(catalog_query("sha256:config-b", "sha256:policy-a"))
        .await?
        .is_none());
    Ok(())
}

#[tokio::test]
async fn catalog_snapshot_returns_none_for_different_policy_revision() -> Result<()> {
    let store = FakeMcpOperatorStore::default();
    store
        .replace_catalog_snapshot(sample_catalog_snapshot(
            "sha256:config-a",
            "sha256:policy-a",
        ))
        .await?;

    assert!(store
        .current_catalog_snapshot(catalog_query("sha256:config-a", "sha256:policy-b"))
        .await?
        .is_none());
    Ok(())
}

#[test]
fn v0_9_3_sse_reason_codes_are_public_contract_strings() {
    let reasons = [
        McpSseReasonCode::EndpointUntrusted.as_str(),
        McpSseReasonCode::NegotiationFailed.as_str(),
        McpSseReasonCode::SessionMissing.as_str(),
        McpSseReasonCode::EventMalformed.as_str(),
        McpSseReasonCode::RequestTimeout.as_str(),
        McpSseReasonCode::ResponseUnmatched.as_str(),
        McpSseReasonCode::StreamClosed.as_str(),
        McpSseReasonCode::EventTooLarge.as_str(),
        McpSseReasonCode::ReconnectRequired.as_str(),
    ];

    assert_eq!(reasons.len(), 9);
    assert!(reasons.iter().all(|reason| reason.starts_with("mcp.sse.")));
    assert!(reasons.contains(&"mcp.sse.endpoint_untrusted"));
    assert!(reasons.contains(&"mcp.sse.event_too_large"));
}

fn catalog_query(config_digest: &str, policy_revision: &str) -> McpCatalogSnapshotQuery {
    McpCatalogSnapshotQuery {
        workspace_id: "bootstrap".to_owned(),
        server_id: "docs".to_owned(),
        config_digest: config_digest.to_owned(),
        policy_revision: policy_revision.to_owned(),
    }
}

fn sample_catalog_snapshot(config_digest: &str, policy_revision: &str) -> McpCatalogSnapshot {
    McpCatalogSnapshot {
        workspace_id: "bootstrap".to_owned(),
        server_id: "docs".to_owned(),
        config_digest: config_digest.to_owned(),
        policy_revision: policy_revision.to_owned(),
        tools: vec![McpCatalogSanitizedToolDescriptor {
            name: "search_docs".to_owned(),
            description: "Search docs".to_owned(),
            input_schema_json: r#"{"type":"object","required":["query"]}"#.to_owned(),
            read_only: true,
            read_only_hint: None,
        }],
        resources: vec![McpCatalogSanitizedResourceDescriptor {
            uri: "file:///README.md".to_owned(),
            name: "Readme".to_owned(),
            content_type: Some("text/markdown".to_owned()),
        }],
        tool_count: 1,
        resource_count: 1,
        degraded_tool_count: 0,
        degraded_resource_count: 0,
        captured_at: "2026-06-23T00:00:00Z".to_owned(),
    }
}

fn evidence(id: &str) -> McpServerCheckEvidence {
    McpServerCheckEvidence {
        evidence_id: id.to_owned(),
        workspace_id: "bootstrap".to_owned(),
        server_id: "docs".to_owned(),
        config_digest: "sha256:config".to_owned(),
        runtime_state: "ready".to_owned(),
        reason_code: "mcp.operator.check.succeeded".to_owned(),
        message: "check succeeded".to_owned(),
        credential_refs: vec!["DOCS_TOKEN".to_owned()],
        trust_state: Some("trusted".to_owned()),
        startup_result: "started".to_owned(),
        timeout_ms: 1000,
        tool_count: 1,
        resource_count: 1,
        degraded_resource_count: 0,
        degraded_tool_count: 0,
        transport: "http".to_owned(),
        endpoint_summary: Some("https://mcp.example.test".to_owned()),
        network_egress_posture: "allowed".to_owned(),
        tls_policy: "required".to_owned(),
        response_byte_bound: 65536,
        transport_error_category: None,
        redaction_marker: "[redacted:mcp.docs]".to_owned(),
        runtime_resolution: None,
        checked_at: match id {
            "one" => "2026-05-25T00:00:01Z".to_owned(),
            _ => "2026-05-25T00:00:02Z".to_owned(),
        },
        ..Default::default()
    }
}
