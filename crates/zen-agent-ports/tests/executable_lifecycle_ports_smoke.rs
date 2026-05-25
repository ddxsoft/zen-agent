use std::sync::{Arc, Mutex};

use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{ExecutableSourceLifecycleEvidence, WorkspaceId};
use zen_agent_ports::{ExecutableSourceLifecycleQuery, ExecutableSourceLifecycleStorePort};

#[derive(Debug, Default, Clone)]
struct FakeExecutableLifecycleStore {
    evidence: Arc<Mutex<Vec<ExecutableSourceLifecycleEvidence>>>,
}

#[async_trait]
impl ExecutableSourceLifecycleStorePort for FakeExecutableLifecycleStore {
    async fn record_executable_source_lifecycle_evidence(
        &self,
        evidence: ExecutableSourceLifecycleEvidence,
    ) -> Result<()> {
        self.evidence.lock().expect("evidence mutex").push(evidence);
        Ok(())
    }

    async fn latest_executable_source_lifecycle_evidence(
        &self,
        workspace_id: &WorkspaceId,
        source_kind: &str,
        source_id: &str,
    ) -> Result<Option<ExecutableSourceLifecycleEvidence>> {
        Ok(self
            .evidence
            .lock()
            .expect("evidence mutex")
            .iter()
            .rev()
            .find(|evidence| {
                evidence.workspace_id == workspace_id.0
                    && evidence.source_kind == source_kind
                    && evidence.source_id == source_id
            })
            .cloned())
    }

    async fn list_executable_source_lifecycle_evidence(
        &self,
        query: ExecutableSourceLifecycleQuery,
    ) -> Result<Vec<ExecutableSourceLifecycleEvidence>> {
        let limit = if query.limit == 0 { 100 } else { query.limit };
        Ok(self
            .evidence
            .lock()
            .expect("evidence mutex")
            .iter()
            .rev()
            .filter(|evidence| evidence.workspace_id == query.workspace_id.0)
            .filter(|evidence| {
                query
                    .source_kind
                    .as_ref()
                    .map(|source_kind| &evidence.source_kind == source_kind)
                    .unwrap_or(true)
            })
            .filter(|evidence| {
                query
                    .source_id
                    .as_ref()
                    .map(|source_id| &evidence.source_id == source_id)
                    .unwrap_or(true)
            })
            .take(limit)
            .cloned()
            .collect())
    }
}

#[tokio::test]
async fn executable_lifecycle_store_records_and_lists_evidence() -> Result<()> {
    let store = FakeExecutableLifecycleStore::default();
    let workspace_id = WorkspaceId("bootstrap".to_owned());

    store
        .record_executable_source_lifecycle_evidence(evidence("one", "disable"))
        .await?;
    store
        .record_executable_source_lifecycle_evidence(evidence("two", "recover"))
        .await?;

    let latest = store
        .latest_executable_source_lifecycle_evidence(
            &workspace_id,
            "plugin.local",
            "plugin.local.echo",
        )
        .await?
        .expect("latest evidence");
    assert_eq!(latest.evidence_id, "two");

    let listed = store
        .list_executable_source_lifecycle_evidence(ExecutableSourceLifecycleQuery {
            workspace_id,
            source_kind: Some("plugin.local".to_owned()),
            source_id: Some("plugin.local.echo".to_owned()),
            limit: 1,
        })
        .await?;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].evidence_id, "two");
    Ok(())
}

fn evidence(id: &str, action: &str) -> ExecutableSourceLifecycleEvidence {
    ExecutableSourceLifecycleEvidence {
        evidence_id: id.to_owned(),
        workspace_id: "bootstrap".to_owned(),
        source_kind: "plugin.local".to_owned(),
        source_id: "plugin.local.echo".to_owned(),
        tool_names: vec!["plugin.echo.run".to_owned()],
        action: action.to_owned(),
        previous_state: "disabled".to_owned(),
        next_state: "catalog_visible".to_owned(),
        reason_code: "executable_source.lifecycle.operator_enabled".to_owned(),
        reason: "operator changed lifecycle state".to_owned(),
        operator_intent_id: Some(format!("intent-{id}")),
        trust_state: Some("trusted".to_owned()),
        credential_refs: vec!["ECHO_TOKEN".to_owned()],
        manifest_digest: "sha256:manifest".to_owned(),
        tool_metadata_digest: "sha256:tool".to_owned(),
        rollback_posture: "evidence_only".to_owned(),
        next_action: None,
        recorded_at: match id {
            "one" => "2026-05-25T00:00:01Z".to_owned(),
            _ => "2026-05-25T00:00:02Z".to_owned(),
        },
    }
}
