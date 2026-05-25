use async_trait::async_trait;
use zen_agent_domain::LocalEcosystemSnapshot;
use zen_agent_ports::{EcosystemCatalogPort, EcosystemSnapshotQuery};

struct StaticEcosystemCatalog {
    snapshot: LocalEcosystemSnapshot,
}

#[async_trait]
impl EcosystemCatalogPort for StaticEcosystemCatalog {
    async fn local_ecosystem_snapshot(
        &self,
        _query: EcosystemSnapshotQuery,
    ) -> anyhow::Result<LocalEcosystemSnapshot> {
        Ok(self.snapshot.clone())
    }
}

#[tokio::test]
async fn ecosystem_catalog_port_returns_side_effect_free_snapshot() {
    let catalog = StaticEcosystemCatalog {
        snapshot: LocalEcosystemSnapshot {
            source_count: 1,
            visible_tool_count: 1,
            side_effects: "none".to_owned(),
            ..LocalEcosystemSnapshot::default()
        },
    };

    let snapshot = catalog
        .local_ecosystem_snapshot(EcosystemSnapshotQuery::default())
        .await
        .expect("snapshot");

    assert_eq!(snapshot.source_count, 1);
    assert_eq!(snapshot.visible_tool_count, 1);
    assert_eq!(snapshot.side_effects, "none");
}
