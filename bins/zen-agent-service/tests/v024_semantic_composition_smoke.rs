#[cfg(feature = "local-embeddings")]
use anyhow::Context;
use anyhow::Result;
use std::path::PathBuf;
#[cfg(feature = "local-embeddings")]
use std::time::Duration;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_app::RuntimeBuilder;
use zen_agent_domain::*;
#[cfg(feature = "local-embeddings")]
use zen_agent_ports::*;
use zen_agent_service::{config::resolve_service_config, memory_retrieval};

fn repository() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}
async fn store(dir: &std::path::Path) -> Result<SqliteRuntimeStateStore> {
    SqliteRuntimeStateStore::connect_v0200_fenced(
        &dir.join("state.db"),
        ApprovalTtlPolicy::new(600, 28800, 86400)?,
    )
    .await
}
fn db_url(dir: &std::path::Path) -> String {
    format!("sqlite://{}", dir.join("state.db").display()).replace('\\', "/")
}
fn fixture_config(
    dir: &std::path::Path,
) -> Result<zen_agent_service::config::ResolvedServiceConfig> {
    let profile = dir.join("profile");
    std::fs::create_dir_all(&profile)?;
    std::fs::write(
        profile.join("service.json"),
        serde_json::to_vec(&serde_json::json!({
        "bind_address":"127.0.0.1:0", "auth":{"mode":"local_dev_single_user"}, "chat_model":{"provider":"stub"}
        }))?,
    )?;
    resolve_service_config(None, Some(db_url(dir)), Some(profile))
}

#[tokio::test]
async fn v024_t32_service_missing_model_reports_setup_needed() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = store(dir.path()).await?;
    let mut config = fixture_config(dir.path())?;
    config.semantic_memory = zen_agent_core::SemanticMemoryConfig {
        enabled: true,
        artifact_dir: dir.path().join("absent-model"),
        identity_manifest: repository().join("packaging/embeddings/v0.22.3/model-lock.json"),
        rebuild_nonce: 13,
    };
    let prepared = memory_retrieval::prepare(config, store.clone()).await;
    assert!(prepared.setup_needed);
    assert!(prepared.deps.is_none());
    let app = prepared
        .apply(
            RuntimeBuilder::sqlite_defaults()
                .with_database_url(db_url(dir.path()))
                .with_sqlite_runtime_state_store(store)
                .with_workspace_root(dir.path().join("workspace")),
        )
        .build()
        .await?;
    let snapshot = app.get_readiness(Default::default()).await?;
    let semantic = snapshot
        .checks
        .iter()
        .find(|c| c.check_id == "memory.semantic")
        .unwrap();
    let evidence: serde_json::Value = serde_json::from_str(&semantic.evidence_json)?;
    assert_eq!(evidence["state"], "setup_needed");
    assert!(prepared.start().is_none());
    Ok(())
}

#[cfg(feature = "local-embeddings")]
#[tokio::test]
async fn v024_t32_service_uses_scoped_semantic_index() -> Result<()> {
    // Required evidence, deliberately not silently skipped without artifacts.
    let model = PathBuf::from(
        std::env::var("ZEN_V0223_MODEL_DIR")
            .context("semantic.model_dir_required_for_production_composition")?,
    );
    let dir = tempfile::tempdir()?;
    let store = store(dir.path()).await?;
    let mut config = fixture_config(dir.path())?;
    config.semantic_memory = zen_agent_core::SemanticMemoryConfig {
        enabled: true,
        artifact_dir: model,
        identity_manifest: repository().join("packaging/embeddings/v0.22.3/model-lock.json"),
        rebuild_nonce: 13,
    };
    let owners = [UserId(uuid::Uuid::new_v4()), UserId(uuid::Uuid::new_v4())];
    for owner in owners {
        store
            .create_user(&TeamUser {
                user_id: owner,
                display_name: "semantic composition".into(),
                org_role: OrgRole::Member,
                enabled: true,
            })
            .await?;
        store
            .create_memory_for_owner(
                &owner,
                MemoryRecord::new_workspace(
                    "shared".into(),
                    "release".into(),
                    "The release code is P314.".into(),
                    time::OffsetDateTime::now_utc(),
                ),
            )
            .await?;
    }
    let prepared = memory_retrieval::prepare(config, store.clone()).await;
    assert!(
        !prepared.setup_needed,
        "a configured local model must load through actual prepare"
    );
    let deps = prepared
        .deps
        .as_ref()
        .context("semantic.production_deps_missing")?;
    let _app = prepared
        .apply(
            RuntimeBuilder::sqlite_defaults()
                .with_database_url(db_url(dir.path()))
                .with_sqlite_runtime_state_store(store.clone())
                .with_workspace_root(dir.path().join("workspace"))
                .with_team_enforced(true)
                .with_team_risk_policy_path(
                    repository().join("packaging/policies/team-risk-policy.toml"),
                ),
        )
        .build()
        .await?;
    let supervisor = prepared
        .start()
        .context("semantic.production_worker_missing")?;
    let scope =
        MemoryVectorIndexScope::new(owners[0], "shared".into(), vec![MemoryScope::Workspace])?;
    assert!(deps.request_scope(&scope)?);
    let ready = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            if deps.snapshot(&scope).await?["state"] == "ready" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        Ok::<_, anyhow::Error>(())
    })
    .await;
    supervisor.stop();
    ready??;
    let query = MemoryRecallQuery {
        owner_id: owners[0],
        workspace_id: "shared".into(),
        session_id: None,
        scopes: vec![MemoryScope::Workspace],
        external_scope: None,
        prompt: "release code".into(),
        limit: 5,
        char_budget: 4096,
        min_score: Some(1),
        now: time::OffsetDateTime::now_utc(),
    };
    let context = deps.query_context(ContextBudgetPolicy::default());
    assert!(!context.remote);
    assert!(context.provider_boundary_ref.is_some());
    let hits = deps
        .index
        .query_memory_vector_candidates(query, &context)
        .await?;
    assert!(!hits.is_empty());
    assert!(store
        .active(&SemanticPartition::parse("USER")?)
        .await?
        .is_none());
    assert!(store
        .active(&SemanticPartition::for_owner(
            &owners[1],
            SemanticPartition::workspace("shared")?
        )?)
        .await?
        .is_none());
    supervisor.shutdown().await?;
    Ok(())
}
